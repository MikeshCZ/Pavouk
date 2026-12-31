mod app;
mod bookmarks;
mod clipboard;
mod cookies;
mod images;
mod js;
mod keys;
mod net;
mod page;
mod pages;
mod platform;
mod player;
mod reader;
mod render;
mod settings;
mod storage;
mod youtube;

use std::ffi::OsStr;
use std::io::Write;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

const USAGE: &str = "\
pavouk – textový prohlížeč webu

Použití:
  pavouk [--reader] [ADRESA | SOUBOR | HLEDANÝ VÝRAZ]
  pavouk --dump [--reader] [--width N] ADRESA    vypíše stránku jako text a skončí

  --reader    režim čtení: z článku zobrazí jen text bez okolí stránky
  --style     ukázková stránka se všemi styly a prvky
  --readme    popis programu: instalace, ovládání a omezení
  --license   licence Pavouka i všech použitých knihoven
  --version   číslo verze

Spolu s --dump se i tyto stránky vypíšou jako text.

V prohlížeči zobrazí nápovědu klávesa „?“.";

fn main() -> ExitCode {
    let mut dump = false;
    let mut reader = false;
    let mut internal = None;
    let mut width = 80;
    let mut words = Vec::new();
    // Jméno souboru na Linuxu nemusí být platné UTF-8.
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        match &*text {
            "-h" | "--help" => return print(USAGE),
            "-V" | "--version" => return print(concat!("pavouk ", env!("CARGO_PKG_VERSION"))),
            "--dump" => dump = true,
            "--reader" => reader = true,
            "--style" | "--readme" | "--license" if internal.is_some() => {
                return fail("--style, --readme a --license nejdou spojit");
            }
            "--style" | "--readme" | "--license" => internal = Some(text.replace("--", "about:")),
            "--width" => match args.next().and_then(|w| w.to_str()?.parse().ok()) {
                Some(w) => width = w,
                None => return fail("--width potřebuje číslo"),
            },
            a if a.starts_with("--") => return fail(&format!("Neznámý přepínač {a}\n\n{USAGE}")),
            _ => words.push(arg.clone()),
        }
    }
    if internal.is_some() && !words.is_empty() {
        return fail("--style, --readme a --license se zadávají bez adresy");
    }
    let url = match &internal {
        Some(page) => net::parse_input(page),
        None => net::parse_argument(words.join(OsStr::new(" "))),
    };
    if dump {
        let Some(url) = url else { return fail("Chybí adresa") };
        return match dump_page(url, width, reader) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    match app::run(url, reader) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e.to_string()),
    }
}

// Zavřená roura (třeba `| head`) není chyba. Makra `println` a `eprintln` by kvůli ní skončila panikou.
fn print(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stdout(), "{message}");
    ExitCode::SUCCESS
}

fn fail(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "{message}");
    ExitCode::FAILURE
}

fn dump_page(url: url::Url, width: usize, reader: bool) -> Result<(), String> {
    let req = net::Request::get(url);
    let internal = if req.url.scheme() == "about" { pages::static_page(req.url.path()) } else { None };
    let res = match internal {
        Some(html) => net::Response { url: req.url.clone(), status: 200, html, pdf: None },
        None => net::fetch(&net::agent(), &req, false, &AtomicBool::new(false))?,
    };
    let page = page::Page::new(req, res);
    let article = if reader { reader::extract(&page) } else { None };
    if reader && article.is_none() {
        eprintln!("Na stránce není článek, vypisuji ji celou");
    }
    let mut out = std::io::stdout().lock();
    // Bez rámečků, aby se výpis dal dál zpracovat a kód z něj kopírovat.
    for line in &render::render(&page, width, None, false, article.as_ref()).lines {
        // Zavřená roura (třeba `| head`) není chyba.
        if writeln!(out, "{}", render::line_text(line).trim_end()).is_err() {
            break;
        }
    }
    Ok(())
}
