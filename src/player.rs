//! Zvuk a video přes `mpv` a dokumenty přes `tdf` přímo v terminálu.

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use ratatui::crossterm::cursor::{MoveTo, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use ratatui::crossterm::terminal::{Clear, ClearType, EnterAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::crossterm::{execute, queue};
use ratatui_image::picker::ProtocolType;
use url::Url;

use crate::js::remove_stale;
use crate::render::{Media, truecolor};

/// Přípony místních souborů, které se smí předat jinému programu.
const MEDIA: &[&str] = &[
    "aac", "avi", "flac", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "mpeg", "mpg", "oga", "ogg", "ogv", "opus", "pdf", "wav", "webm",
];

/// Co se má přehrát nebo zobrazit, jakmile rozhraní uvolní terminál.
pub struct Playback {
    pub target: OsString,
    pub kind: Media,
    pub protocol: ProtocolType,
    /// Soubor vznikl jen pro zobrazení a má se pak smazat i se složkou.
    pub temporary: bool,
}

/// Co předat jinému programu, aby otevřel zvuk, video nebo PDF.
pub fn playable(url: &Url) -> Result<OsString, String> {
    let path = match url.scheme() {
        "about" => {
            let data = sample(url.path()).ok_or("Taková ukázka není")?;
            let dirs = directories::ProjectDirs::from("", "", "pavouk").ok_or("Neznámý domovský adresář")?;
            let path = dirs.cache_dir().join(url.path());
            std::fs::create_dir_all(dirs.cache_dir())
                .and_then(|()| std::fs::write(&path, data))
                .map_err(|e| format!("Ukázku se nepodařilo uložit: {e}"))?;
            path
        }
        "file" => {
            let path = url.to_file_path().map_err(|()| "Neplatná cesta k souboru")?;
            // Systém by jinak místo videa mohl spustit třeba program.
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !path.is_file() || !MEDIA.contains(&extension.as_str()) {
                return Err(format!("{} není zvuk, video ani PDF", path.display()));
            }
            path
        }
        _ => return Ok(url.as_str().into()),
    };
    Ok(path.into())
}

pub fn sample(name: &str) -> Option<&'static [u8]> {
    match name {
        "ukazka.mp4" => Some(include_bytes!("../assets/ukazka.mp4")),
        "ukazka.pdf" => Some(include_bytes!("../assets/ukazka.pdf")),
        "ukazka.mp3" => Some(include_bytes!("../assets/ukazka.mp3")),
        _ => None,
    }
}

/// Uloží stažený dokument tak, aby ho mohl číst jen vlastník: mohl by být za přihlášením. Smaže ho `play`.
pub fn save(url: &Url, data: &[u8]) -> Result<OsString, String> {
    let write = || -> io::Result<PathBuf> {
        let dirs = directories::ProjectDirs::from("", "", "pavouk")
            .ok_or_else(|| io::Error::other("neznámý domovský adresář"))?;
        remove_stale(dirs.cache_dir(), "pdf-");
        let dir = dirs.cache_dir().join(format!("pdf-{}", std::process::id()));
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let path = dir.join(file_name(url));
        std::fs::write(&path, data)?;
        Ok(path)
    };
    write().map(Into::into).map_err(|e| format!("Dokument se nepodařilo uložit: {e}"))
}

/// Jméno souboru podle adresy. Prohlížeč ho ukazuje v záhlaví.
fn file_name(url: &Url) -> String {
    let last = url.path_segments().and_then(|mut s| s.rfind(|s| !s.is_empty())).unwrap_or("");
    let last = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
    let safe = |c: char| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '_' };
    let name: String = last.trim_start_matches('.').chars().map(safe).take(60).collect();
    let stem = match name.to_ascii_lowercase().strip_suffix(".pdf") {
        // Převod na malá písmena ASCII nemění délku.
        Some(stem) => &name[..stem.len()],
        None => &name,
    };
    format!("{}.pdf", if stem.is_empty() { "dokument" } else { stem })
}

/// Program, který daný obsah ukáže přímo v terminálu.
fn program(kind: Media) -> &'static str {
    if kind == Media::Document { "tdf" } else { "mpv" }
}

pub fn available(kind: Media, protocol: ProtocolType) -> bool {
    // Video složené ze znaků se dá sledovat, stránka textu by byla nečitelná.
    if kind == Media::Document && protocol == ProtocolType::Halfblocks {
        return false;
    }
    let name = program(kind);
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

/// Předá terminál jinému programu a počká, až skončí. Volající pak musí celou obrazovku překreslit.
pub fn play(playback: &Playback) -> Result<(), String> {
    // Ctrl+C dostane celá skupina procesů, ukončit má ale jen spuštěný program. Ten si obsluhu vrátí na výchozí.
    extern "C" fn ignore(_: libc::c_int) {}
    let handler = ignore as extern "C" fn(libc::c_int);
    let before = unsafe { libc::signal(libc::SIGINT, handler as libc::sighandler_t) };
    let result = hand_over(playback);
    if before != libc::SIG_ERR {
        unsafe { libc::signal(libc::SIGINT, before) };
    }
    if let Some(dir) = Path::new(&playback.target).parent().filter(|_| playback.temporary) {
        let _ = std::fs::remove_dir_all(dir);
    }
    let name = program(playback.kind);
    match result.map_err(|e| format!("{name} se nepodařilo spustit: {e}"))?.code() {
        // U mpv znamená 4 ukončení signálem, tedy třeba Ctrl+C.
        Some(0 | 4) | None => Ok(()),
        Some(_) => Err(format!("{name} soubor nedokáže otevřít, klávesa o zkusí výchozí aplikaci")),
    }
}

fn hand_over(playback: &Playback) -> io::Result<ExitStatus> {
    let mut out = io::stdout();
    queue!(out, DisableMouseCapture, DisableBracketedPaste, Clear(ClearType::All), MoveTo(0, 0), Show)?;
    if playback.kind == Media::Audio {
        writeln!(out, "Přehrávám zvuk.  mezerník: pauza   ← →: posun   9 0: hlasitost   q: zpět do Pavouka\n")?;
    }
    out.flush()?;
    disable_raw_mode()?;
    let status = Command::new(program(playback.kind)).args(arguments(playback)).status();

    // Program po sobě mohl přepnout na běžnou obrazovku.
    enable_raw_mode()?;
    execute!(out, EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
    // Klávesy stisknuté na konci nepatří stránce.
    while event::poll(std::time::Duration::ZERO)? {
        event::read()?;
    }
    status
}

fn arguments(playback: &Playback) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = match playback.kind {
        // Dostává vždy úplnou cestu k místnímu souboru.
        Media::Document => return vec![playback.target.clone()],
        Media::Video => {
            // Co mpv neumí, to přeskočí. Kreslení ze znaků funguje všude.
            let output = match playback.protocol {
                ProtocolType::Kitty => "--vo=kitty,tct",
                ProtocolType::Sixel | ProtocolType::Iterm2 => "--vo=sixel,tct",
                ProtocolType::Halfblocks => "--vo=tct",
            };
            let colors = if truecolor() { "--vo-tct-256=no" } else { "--vo-tct-256=yes" };
            vec![output.into(), colors.into(), "--really-quiet".into()]
        }
        Media::Audio => vec!["--no-video".into(), "--force-window=no".into(), "--term-osd-bar=yes".into()],
    };
    // Adresa pochází ze stránky, nesmí se vyložit jako přepínač.
    arguments.extend(["--ytdl=no", "--"].map(OsString::from));
    arguments.push(playback.target.clone());
    arguments
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn plays_only_media() {
        let dir = std::env::temp_dir().join(format!("pavouk-test-media-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("adresar.mp4")).unwrap();
        for name in ["a.MP4", "program.command"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let check = |name: &str| playable(&Url::from_file_path(dir.join(name)).unwrap()).is_ok();
        let result = ["a.MP4", "program.command", "adresar.mp4", "chybi.mp4"].map(check);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(result, [true, false, false, false]);

        let web = Url::parse("https://example.com/v.mp4").unwrap();
        assert_eq!(playable(&web).unwrap(), "https://example.com/v.mp4");
    }

    #[test]
    fn names_documents() {
        let name = |url| file_name(&Url::parse(url).unwrap());
        assert_eq!(name("https://a.cz/x/V%C3%BDkaz%202026.pdf?a=1"), "Výkaz 2026.pdf");
        assert_eq!(name("https://arxiv.org/pdf/1706.03762"), "1706.03762.pdf");
        assert_eq!(name("https://a.cz/..%2F..%2Fetc.pdf"), "_.._etc.pdf");
        assert_eq!(name("https://a.cz/A.PDF"), "A.pdf");
        assert_eq!(name("https://a.cz/"), "dokument.pdf");
    }

    #[test]
    fn documents_need_real_graphics() {
        assert!(!available(Media::Document, ProtocolType::Halfblocks));
    }

    #[test]
    fn address_is_never_an_option() {
        let playback = Playback {
            target: "--script=x".into(),
            kind: Media::Video,
            protocol: ProtocolType::Kitty,
            temporary: false,
        };
        let arguments = arguments(&playback);
        assert_eq!(arguments[0], OsStr::new("--vo=kitty,tct"));
        assert_eq!(arguments[arguments.len() - 2..], ["--", "--script=x"]);
    }
}
