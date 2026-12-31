//! Soubory programu na disku: kde leží a jak se bezpečně zapisují.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::platform;

/// Složky pro data, nastavení a dočasné soubory. `None`, když systém nezná domovský adresář.
pub fn dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "pavouk")
}

/// Soubory, ve kterých si program pamatuje data mezi spuštěními. `None` znamená, že je není kam uložit.
#[derive(Default)]
pub struct Paths {
    pub bookmarks: Option<PathBuf>,
    pub cookies: Option<PathBuf>,
    pub settings: Option<PathBuf>,
}

impl Paths {
    pub fn of_user() -> Self {
        let Some(dirs) = dirs() else { return Self::default() };
        Self {
            bookmarks: Some(dirs.data_dir().join("bookmarks.tsv")),
            cookies: Some(dirs.data_dir().join("cookies.json")),
            settings: Some(dirs.config_dir().join("settings.json")),
        }
    }
}

/// Zámek proti souběžnému zápisu; uvolní se zavřením souboru.
pub fn lock(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = platform::private_file(&path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

/// Nahradí celý soubor najednou, takže po pádu nezůstane napůl zapsaný.
/// Cookies fungují jako hesla, takže ho smí číst jen vlastník.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    platform::private_file(&tmp)?.write_all(data)?;
    fs::rename(&tmp, path)
}

/// Smaže složky pojmenované číslem procesu, které zbyly po násilně ukončeném Pavoukovi.
pub fn remove_stale(cache: &Path, prefix: &str) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(prefix)).and_then(|p| p.parse::<i32>().ok());
        if pid.is_some_and(|pid| !platform::process_exists(pid)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn removes_only_stale_profiles() {
        let mut child = Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();

        let cache = std::env::temp_dir().join(format!("pavouk-test-profiles-{}", std::process::id()));
        let running = cache.join(format!("firefox-{}", std::process::id()));
        let stale = cache.join(format!("firefox-{dead}"));
        std::fs::create_dir_all(&running).unwrap();
        std::fs::create_dir_all(&stale).unwrap();

        remove_stale(&cache, "firefox-");
        let result = (running.exists(), stale.exists());
        std::fs::remove_dir_all(&cache).unwrap();
        assert_eq!(result, (true, false));
    }
}
