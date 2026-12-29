//! Zkouší hotový program z příkazové řádky.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Output, Stdio};

fn pavouk(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pavouk")).args(args).stdin(Stdio::null()).output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn prints_version() {
    for switch in ["--version", "-V"] {
        let out = pavouk(&[switch]);
        assert!(out.status.success());
        assert_eq!(text(&out.stdout), format!("pavouk {}\n", env!("CARGO_PKG_VERSION")));
    }
}

#[test]
fn refuses_to_run_without_terminal() {
    let out = pavouk(&[]);
    assert_eq!(out.status.code(), Some(1));
    // Žádná panika a nic pro terminál v přesměrovaném výstupu.
    assert!(out.stdout.is_empty());
    assert!(text(&out.stderr).starts_with("Pavouk potřebuje terminál"), "{}", text(&out.stderr));
}

#[test]
fn survives_closed_pipe() {
    for switch in ["--help", "--version", "--neznamy"] {
        let closed = || {
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            writer
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_pavouk"));
        let status = command.arg(switch).stdout(closed()).stderr(closed()).status().unwrap();
        // Panika by skončila kódem 101.
        assert_eq!(status.code(), Some((switch == "--neznamy") as i32), "{switch}");
    }
}

#[test]
fn accepts_file_name_outside_utf8() {
    let dir = std::env::temp_dir().join(format!("pavouk-test-bytes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(OsStr::from_bytes(b"\xff.html"));
    // macOS takový soubor vytvořit nedovolí, pak má program jen srozumitelně skončit.
    let created = std::fs::write(&path, "<p>obsah</p>").is_ok();
    let out = Command::new(env!("CARGO_BIN_EXE_pavouk")).arg("--dump").arg(&path).output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(out.status.code(), Some(!created as i32), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), if created { "obsah\n" } else { "" });
}

#[test]
fn opens_file_from_current_folder() {
    let dir = std::env::temp_dir().join(format!("pavouk-test-cli-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("vnorena")).unwrap();
    std::fs::write(dir.join("moje stranka.html"), "<p>místní soubor</p>").unwrap();
    let dump = |folder: &str, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pavouk"));
        text(&command.arg("--dump").args(args).current_dir(dir.join(folder)).output().unwrap().stdout)
    };
    let found = [
        dump("", &["moje stranka.html"]),
        dump("", &["moje", "stranka.html"]),
        dump("vnorena", &["../moje stranka.html"]),
    ];
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found, ["místní soubor\n"; 3]);
}
