//! Načítání stránek s JavaScriptem přes headless Firefox (protokol WebDriver BiDi).
//!
//! Firefox vlastní jediné vlákno, které běží až do konce programu. Je to nutné: PDEATHSIG se
//! váže na vlákno, které proces spustilo, ne na celý program.

use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};
use url::Url;

use crate::net::Response;

/// Po této době bez použití se Firefox ukončí, aby nezabíral paměť.
const IDLE: Duration = Duration::from_secs(180);
const START_TIMEOUT: Duration = Duration::from_secs(60);
const LOAD_TIMEOUT: Duration = Duration::from_secs(45);
/// Jak dlouho po načtení nejvýš čekat, až skripty přestanou stránku měnit.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(100);

const PREFS: &str = r#"
user_pref("remote.active-protocols", 1);
user_pref("permissions.default.image", 2);
user_pref("media.autoplay.default", 5);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.page", 0);
user_pref("browser.newtabpage.enabled", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.enabled", false);
user_pref("app.normandy.enabled", false);
user_pref("app.update.enabled", false);
user_pref("extensions.update.enabled", false);
user_pref("browser.download.folderList", 2);
"#;

const PROBE: &str = "document.readyState + ' ' + document.documentElement.innerHTML.length";

/// Promítne do HTML to, co ví jen živý prohlížeč: skryté prvky a stav formulářů.
const SNAPSHOT: &str = r#"(() => {
  for (const e of document.querySelectorAll('body *'))
    if (getComputedStyle(e).display === 'none' && e.localName !== 'option') e.setAttribute('hidden', '');
  for (const e of document.querySelectorAll('input')) {
    if (e.type === 'checkbox' || e.type === 'radio') e.toggleAttribute('checked', e.checked);
    else if (e.type !== 'file') e.setAttribute('value', e.value);
  }
  for (const e of document.querySelectorAll('textarea')) e.textContent = e.value;
  for (const e of document.querySelectorAll('option')) e.toggleAttribute('selected', e.selected);
  const nav = performance.getEntriesByType('navigation')[0];
  return JSON.stringify({
    url: location.href,
    status: (nav && nav.responseStatus) || 200,
    html: document.documentElement.outerHTML,
  });
})()"#;

type Reply = Box<dyn FnOnce(Result<Response, String>) + Send>;

struct Job {
    url: Url,
    cancel: Arc<AtomicBool>,
    reply: Reply,
}

/// Vlákno s Firefoxem. Při zahození Firefox ukončí a počká na úklid.
pub struct Worker {
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { tx: Some(tx), thread: Some(std::thread::spawn(move || work(rx))) }
    }

    pub fn load(&self, url: Url, cancel: Arc<AtomicBool>, reply: Reply) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job { url, cancel, reply });
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(rx: Receiver<Job>) {
    let mut firefox: Option<Firefox> = None;
    loop {
        let job = match rx.recv_timeout(IDLE) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                firefox = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if job.cancel.load(Ordering::Relaxed) {
            continue;
        }
        if firefox.as_mut().is_some_and(|f| !f.alive()) {
            firefox = None;
        }
        let result = match &mut firefox {
            Some(f) => f.load(&job.url, &job.cancel),
            None => Firefox::start(&job.cancel).and_then(|f| firefox.insert(f).load(&job.url, &job.cancel)),
        };
        (job.reply)(result);
    }
}

/// Proces s jednorázovým profilem. Při zahození se ukončí a profil se smaže.
struct Process {
    child: Child,
    profile: PathBuf,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Procesy pro obsah stránek končí o chvilku později a ještě mohou zapisovat.
        for _ in 0..20 {
            match std::fs::remove_dir_all(&self.profile) {
                Err(e) if e.kind() != ErrorKind::NotFound => std::thread::sleep(TICK),
                _ => break,
            }
        }
    }
}

struct Firefox {
    socket: WebSocket<TcpStream>,
    process: Process,
    next_id: u64,
    broken: bool,
}

impl Firefox {
    fn start(cancel: &AtomicBool) -> Result<Self, String> {
        let fail = |e: std::io::Error| format!("Firefox se nepodařilo připravit: {e}");
        let cache = directories::ProjectDirs::from("", "", "pavouk")
            .ok_or("Neznámý domovský adresář")?
            .cache_dir()
            .to_path_buf();
        remove_stale(&cache, "firefox-");
        let profile = cache.join(format!("firefox-{}", std::process::id()));
        let downloads = profile.join("downloads");
        std::fs::create_dir_all(&downloads).map_err(fail)?;
        let dir = json!(downloads.to_string_lossy());
        let prefs = format!("{PREFS}user_pref(\"browser.download.dir\", {dir});\n");
        std::fs::write(profile.join("user.js"), prefs).map_err(fail)?;

        let mut command = Command::new(firefox_program());
        command
            .args(["--headless", "--no-remote", "--remote-debugging-port=0", "--profile"])
            .arg(&profile)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0);
        // Firefox i s vlastním profilem čte profiles.ini uživatele. K datům jiných aplikací ale macOS
        // terminál bez povolení nepustí a Firefox by skončil, proto dostane jednorázový domov.
        #[cfg(target_os = "macos")]
        {
            let home = profile.join("home");
            std::fs::create_dir_all(home.join("Library/Application Support")).map_err(fail)?;
            command.env("CFFIXED_USER_HOME", home);
        }
        // SAFETY: mezi fork a exec se volá jen prctl, což je bezpečné systémové volání.
        #[cfg(target_os = "linux")]
        unsafe {
            command.pre_exec(|| {
                // Firefox skončí, i když Pavouka zabije třeba zavření terminálu.
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| {
            let _ = std::fs::remove_dir_all(&profile);
            if e.kind() == ErrorKind::NotFound { "Firefox není nainstalovaný".to_string() } else { fail(e) }
        })?;
        let mut process = Process { child, profile };

        // Výstup je nutné číst pořád, jinak by se Firefox zasekl na plné rouře.
        let stderr = process.child.stderr.take().ok_or("Chybí výstup Firefoxu")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some((_, address)) = line.split_once("WebDriver BiDi listening on ws://") {
                    let _ = tx.send(address.trim().to_string());
                }
            }
        });
        let deadline = Instant::now() + START_TIMEOUT;
        let address = loop {
            match rx.recv_timeout(TICK) {
                Ok(address) => break address,
                Err(RecvTimeoutError::Disconnected) => return Err("Firefox se nepodařilo spustit".into()),
                Err(RecvTimeoutError::Timeout) => check(cancel, deadline)?,
            }
        };

        let connect = |e: String| format!("K Firefoxu se nepodařilo připojit: {e}");
        let stream = TcpStream::connect(&address).map_err(|e| connect(e.to_string()))?;
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(fail)?;
        let (socket, _) =
            tungstenite::client(format!("ws://{address}/session"), stream).map_err(|e| connect(e.to_string()))?;
        // Krátké čekání při čtení, aby šlo načítání kdykoli zrušit.
        socket.get_ref().set_read_timeout(Some(TICK)).map_err(fail)?;
        let mut firefox = Self { socket, process, next_id: 0, broken: false };
        let caps = json!({"capabilities": {"alwaysMatch": {"unhandledPromptBehavior": {"default": "dismiss"}}}});
        firefox.call("session.new", caps, cancel, deadline)?;
        Ok(firefox)
    }

    fn alive(&mut self) -> bool {
        !self.broken && matches!(self.process.child.try_wait(), Ok(None))
    }

    fn send(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.next_id += 1;
        let text = json!({"id": self.next_id, "method": method, "params": params}).to_string();
        self.socket.send(Message::text(text)).map_err(|e| {
            self.broken = true;
            format!("Spojení s Firefoxem selhalo: {e}")
        })?;
        Ok(self.next_id)
    }

    fn call(&mut self, method: &str, params: Value, cancel: &AtomicBool, deadline: Instant) -> Result<Value, String> {
        let id = self.send(method, params)?;
        loop {
            check(cancel, deadline)?;
            let message = match self.socket.read() {
                Ok(m) => m,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    continue;
                }
                Err(e) => {
                    self.broken = true;
                    return Err(format!("Spojení s Firefoxem selhalo: {e}"));
                }
            };
            let Message::Text(text) = message else { continue };
            let Ok(mut value) = serde_json::from_str::<Value>(&text) else { continue };
            // Události a odpovědi na dřívější zrušené příkazy se přeskočí.
            if value["id"].as_u64() != Some(id) {
                continue;
            }
            if value["type"] == "error" {
                let reason = value["message"].as_str().or(value["error"].as_str()).unwrap_or("neznámá chyba");
                return Err(format!("Firefox: {}", reason.lines().next().unwrap_or("")));
            }
            return Ok(value["result"].take());
        }
    }

    fn load(&mut self, url: &Url, cancel: &AtomicBool) -> Result<Response, String> {
        let deadline = Instant::now() + LOAD_TIMEOUT;
        let tab = self.call("browsingContext.create", json!({"type": "tab"}), cancel, deadline)?;
        let context = tab["context"].as_str().ok_or("Firefox neotevřel panel")?.to_string();
        let result = self.load_in(&context, url, cancel, deadline);
        // Panel se zavře i po chybě nebo zrušení. Na odpověď se nečeká.
        let _ = self.send("browsingContext.close", json!({"context": context}));
        result
    }

    fn load_in(&mut self, tab: &str, url: &Url, cancel: &AtomicBool, deadline: Instant) -> Result<Response, String> {
        let params = json!({"context": tab, "url": url.as_str(), "wait": "interactive"});
        self.call("browsingContext.navigate", params, cancel, deadline)?;

        // Hotovo je, když se délka stránky třikrát po sobě nezmění.
        let settled = (Instant::now() + SETTLE_TIMEOUT).min(deadline);
        let mut last = String::new();
        let mut stable = 0;
        while stable < 3 && Instant::now() < settled {
            // Chyba tu znamená, že stránka právě přechází jinam; zkusí se to znovu.
            let now = self.evaluate(tab, PROBE, cancel, settled).unwrap_or_default();
            check(cancel, deadline)?;
            stable = if now == last && now.starts_with("complete") { stable + 1 } else { 0 };
            last = now;
            std::thread::sleep(Duration::from_millis(300));
        }

        let text = self.evaluate(tab, SNAPSHOT, cancel, deadline)?;
        let snapshot: Value = serde_json::from_str(&text).map_err(|e| format!("Neplatná odpověď Firefoxu: {e}"))?;
        Ok(Response {
            url: snapshot["url"].as_str().and_then(|u| Url::parse(u).ok()).unwrap_or_else(|| url.clone()),
            status: snapshot["status"].as_u64().unwrap_or(200) as u16,
            html: snapshot["html"].as_str().unwrap_or("").to_string(),
            pdf: None,
        })
    }

    /// Spustí výraz odděleně od skriptů stránky, takže ho nemohou podvrhnout.
    fn evaluate(&mut self, tab: &str, code: &str, cancel: &AtomicBool, deadline: Instant) -> Result<String, String> {
        let params = json!({
            "expression": code,
            "target": {"context": tab, "sandbox": "pavouk"},
            "awaitPromise": false,
        });
        let result = self.call("script.evaluate", params, cancel, deadline)?;
        match result["result"]["value"].as_str() {
            Some(text) => Ok(text.to_string()),
            None => Err(format!("Skript ve Firefoxu selhal: {}", result["exceptionDetails"]["text"])),
        }
    }
}

fn check(cancel: &AtomicBool, deadline: Instant) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Načítání zrušeno".into())
    } else if Instant::now() > deadline {
        Err("Firefox neodpověděl včas".into())
    } else {
        Ok(())
    }
}

/// Na macOS Firefox nebývá v PATH, proto se nejdřív hledá mezi aplikacemi.
fn firefox_program() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        const APP: &str = "Applications/Firefox.app/Contents/MacOS/firefox";
        let home = directories::BaseDirs::new().map(|d| d.home_dir().join(APP));
        if let Some(path) = [Some(Path::new("/").join(APP)), home].into_iter().flatten().find(|p| p.exists()) {
            return path;
        }
    }
    PathBuf::from("firefox")
}

fn process_exists(pid: i32) -> bool {
    // SAFETY: signál 0 nic neposílá, jen ověří, že proces existuje.
    let sent = unsafe { libc::kill(pid, 0) } == 0;
    // EPERM znamená, že proces běží, ale patří někomu jinému.
    sent || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Smaže složky pojmenované číslem procesu, které zbyly po násilně ukončeném Pavoukovi.
pub fn remove_stale(cache: &Path, prefix: &str) {
    for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(prefix)).and_then(|p| p.parse::<i32>().ok());
        if pid.is_some_and(|pid| !process_exists(pid)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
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
