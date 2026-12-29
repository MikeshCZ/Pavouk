//! Přehrávání zvuku a videa přes `mpv` přímo v terminálu a příprava souborů pro jiné programy.

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::Command;

use ratatui::crossterm::cursor::{MoveTo, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use ratatui::crossterm::terminal::{Clear, ClearType, EnterAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::crossterm::{execute, queue};
use ratatui_image::picker::ProtocolType;
use url::Url;

use crate::render::truecolor;

/// Přípony místních souborů, které se smí předat jinému programu.
const MEDIA: &[&str] = &[
    "aac", "avi", "flac", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "mpeg", "mpg", "oga", "ogg", "ogv", "opus", "pdf", "wav", "webm",
];

/// Co se má přehrát, jakmile rozhraní uvolní terminál.
pub struct Playback {
    pub target: OsString,
    pub video: bool,
    pub protocol: ProtocolType,
}

/// Co předat přehrávači, aby přehrál zvuk nebo video.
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

pub fn available() -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("mpv").is_file()))
}

/// Předá terminál `mpv` a počká, až skončí. Volající pak musí celou obrazovku překreslit.
pub fn play(playback: &Playback) -> io::Result<()> {
    // Ctrl+C dostane celá skupina procesů, ukončit má ale jen mpv. To si obsluhu signálu spuštěním vrátí na výchozí.
    extern "C" fn ignore(_: libc::c_int) {}
    let handler = ignore as extern "C" fn(libc::c_int);
    let before = unsafe { libc::signal(libc::SIGINT, handler as libc::sighandler_t) };
    let result = hand_over(playback);
    if before != libc::SIG_ERR {
        unsafe { libc::signal(libc::SIGINT, before) };
    }
    result
}

fn hand_over(playback: &Playback) -> io::Result<()> {
    let mut out = io::stdout();
    queue!(out, DisableMouseCapture, DisableBracketedPaste, Clear(ClearType::All), MoveTo(0, 0), Show)?;
    if !playback.video {
        writeln!(out, "Přehrávám zvuk.  mezerník: pauza   ← →: posun   9 0: hlasitost   q: zpět do Pavouka\n")?;
    }
    out.flush()?;
    disable_raw_mode()?;
    let status = Command::new("mpv").args(arguments(playback)).status();

    // Mpv po sobě mohlo přepnout na běžnou obrazovku.
    enable_raw_mode()?;
    execute!(out, EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
    // Klávesy stisknuté na konci přehrávání nepatří stránce.
    while event::poll(std::time::Duration::ZERO)? {
        event::read()?;
    }
    match status?.code() {
        // 4 znamená ukončení signálem, tedy třeba Ctrl+C.
        Some(0 | 4) | None => Ok(()),
        Some(_) => Err(io::Error::other("mpv soubor nedokázalo přehrát")),
    }
}

fn arguments(playback: &Playback) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = if playback.video {
        // Co mpv neumí, to přeskočí. Kreslení ze znaků funguje všude.
        let output = match playback.protocol {
            ProtocolType::Kitty => "--vo=kitty,tct",
            ProtocolType::Sixel | ProtocolType::Iterm2 => "--vo=sixel,tct",
            ProtocolType::Halfblocks => "--vo=tct",
        };
        let colors = if truecolor() { "--vo-tct-256=no" } else { "--vo-tct-256=yes" };
        vec![output.into(), colors.into(), "--really-quiet".into()]
    } else {
        vec!["--no-video".into(), "--force-window=no".into(), "--term-osd-bar=yes".into()]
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
    fn address_is_never_an_option() {
        let playback = Playback { target: "--script=x".into(), video: true, protocol: ProtocolType::Kitty };
        let arguments = arguments(&playback);
        assert_eq!(arguments[0], OsStr::new("--vo=kitty,tct"));
        assert_eq!(arguments[arguments.len() - 2..], ["--", "--script=x"]);
    }
}
