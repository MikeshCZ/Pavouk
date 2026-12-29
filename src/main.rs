mod app;
mod cookies;
mod images;
mod js;
mod net;
mod page;
mod player;
mod reader;
mod render;

use std::process::ExitCode;

const USAGE: &str = "\
pavouk – textový prohlížeč webu

Použití:
  pavouk [--reader] [ADRESA | SOUBOR | HLEDANÝ VÝRAZ]
  pavouk --dump [--reader] [--width N] ADRESA    vypíše stránku jako text a skončí

  --reader    režim čtení: z článku zobrazí jen text bez okolí stránky
  --style     ukázková stránka se všemi styly a prvky, s --dump ji vypíše jako text

V prohlížeči zobrazí nápovědu klávesa „?“.";

const STYLE_URL: &str = "about:style";

fn main() -> ExitCode {
    let mut dump = false;
    let mut reader = false;
    let mut style = false;
    let mut width = 80;
    let mut words = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--dump" => dump = true,
            "--reader" => reader = true,
            "--style" => style = true,
            "--width" => match args.next().and_then(|w| w.parse().ok()) {
                Some(w) => width = w,
                None => return fail("--width potřebuje číslo"),
            },
            a if a.starts_with("--") => return fail(&format!("Neznámý přepínač {a}\n\n{USAGE}")),
            _ => words.push(arg),
        }
    }
    if style && !words.is_empty() {
        return fail("--style se zadává bez adresy");
    }
    let input = if style { STYLE_URL.to_string() } else { words.join(" ") };
    let url = net::parse_input(&input);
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

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

fn dump_page(url: url::Url, width: usize, reader: bool) -> Result<(), String> {
    use std::io::Write;
    let req = net::Request::get(url);
    let res = if req.url.as_str() == STYLE_URL {
        net::Response { url: req.url.clone(), status: 200, html: app::STYLE.into(), pdf: None }
    } else {
        net::fetch(&net::agent(), &req, false)?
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
