//! Soubory programu na disku: kde leží a jak se bezpečně zapisují.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use directories::ProjectDirs;

/// Složky pro data, nastavení a dočasné soubory. `None`, když systém nezná domovský adresář.
pub fn dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "pavouk")
}

/// Zámek proti souběžnému zápisu; uvolní se zavřením souboru.
pub fn lock(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = private(&path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

/// Cookies fungují jako hesla, takže soubor smí číst jen vlastník.
fn private(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)
}

/// Nahradí celý soubor najednou, takže po pádu nezůstane napůl zapsaný.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    private(&tmp)?.write_all(data)?;
    fs::rename(&tmp, path)
}

/// Smaže složky pojmenované číslem procesu, které zbyly po násilně ukončeném Pavoukovi.
pub fn remove_stale(cache: &Path, prefix: &str) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(prefix)).and_then(|p| p.parse::<i32>().ok());
        if pid.is_some_and(|pid| !process_exists(pid)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn process_exists(pid: i32) -> bool {
    // SAFETY: signál 0 nic neposílá, jen ověří, že proces existuje.
    let sent = unsafe { libc::kill(pid, 0) } == 0;
    // EPERM znamená, že proces běží, ale patří někomu jinému.
    sent || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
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
