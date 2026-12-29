mod app;
mod cookies;
mod images;
mod js;
mod net;
mod page;
mod render;

use std::process::ExitCode;

const USAGE: &str = "\
pavouk – textový prohlížeč webu

Použití:
  pavouk [ADRESA | SOUBOR | HLEDANÝ VÝRAZ]
  pavouk --dump [--width N] ADRESA    vypíše stránku jako text a skončí

V prohlížeči zobrazí nápovědu klávesa „?“.";

fn main() -> ExitCode {
    let mut dump = false;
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
            "--width" => match args.next().and_then(|w| w.parse().ok()) {
                Some(w) => width = w,
                None => return fail("--width potřebuje číslo"),
            },
            a if a.starts_with("--") => return fail(&format!("Neznámý přepínač {a}\n\n{USAGE}")),
            _ => words.push(arg),
        }
    }
    let url = net::parse_input(&words.join(" "));
    if dump {
        let Some(url) = url else { return fail("Chybí adresa") };
        return match dump_page(url, width) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    match app::run(url) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e.to_string()),
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

fn dump_page(url: url::Url, width: usize) -> Result<(), String> {
    use std::io::Write;
    let req = net::Request::get(url);
    let res = net::fetch(&net::agent(), &req)?;
    let page = page::Page::new(req, res);
    let mut out = std::io::stdout().lock();
    // Bez rámečků, aby se výpis dal dál zpracovat a kód z něj kopírovat.
    for line in &render::render(&page, width, None, false).lines {
        // Zavřená roura (třeba `| head`) není chyba.
        if writeln!(out, "{}", render::line_text(line).trim_end()).is_err() {
            break;
        }
    }
    Ok(())
}
