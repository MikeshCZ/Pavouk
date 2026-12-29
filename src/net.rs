//! Stahování stránek a převod bajtů na text.

use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1250, WINDOWS_1252};
use ureq::ResponseExt;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::Url;

const MAX_BODY: u64 = 10 * 1024 * 1024;
const MAX_PDF: u64 = 200 * 1024 * 1024;
const TIMEOUT: Option<Duration> = Some(Duration::from_secs(30));
/// Velké dokumenty se smí stahovat déle, dokud data přicházejí.
const PDF_TIMEOUT: Option<Duration> = Some(Duration::from_secs(600));
#[cfg(target_os = "macos")]
const USER_AGENT: &str = concat!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15) pavouk/", env!("CARGO_PKG_VERSION"));
#[cfg(not(target_os = "macos"))]
const USER_AGENT: &str = concat!("Mozilla/5.0 (X11; Linux x86_64) pavouk/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub url: Url,
    /// `Some` znamená POST s těmito poli.
    pub post: Option<Vec<(String, String)>>,
    /// Načíst přes Firefox, aby proběhl JavaScript.
    pub js: bool,
}

impl Request {
    pub fn get(url: Url) -> Self {
        Self { url, post: None, js: false }
    }
}

pub struct Response {
    pub url: Url,
    pub status: u16,
    pub html: String,
    /// Místo stránky přišel dokument PDF, `html` je jen upozornění. Prázdný obsah znamená, že se nestáhl.
    pub pdf: Option<Vec<u8>>,
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(TIMEOUT)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .build()
        .into()
}

/// S `documents` stáhne i obsah PDF, jinak jen oznámí, že jde o dokument. Nastavením `cancel` se stahování přeruší.
pub fn fetch(agent: &ureq::Agent, req: &Request, documents: bool, cancel: &AtomicBool) -> Result<Response, String> {
    match req.url.scheme() {
        "http" | "https" => fetch_http(agent, req, documents, cancel),
        "file" => fetch_file(&req.url),
        other => Err(format!("Schéma „{other}:“ neumím otevřít")),
    }
}

fn fetch_http(agent: &ureq::Agent, req: &Request, documents: bool, cancel: &AtomicBool) -> Result<Response, String> {
    let mut target = req.url.clone();
    target.set_fragment(None);
    let accept = "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5";
    let lang = "cs,en;q=0.7";
    let limit = if documents { PDF_TIMEOUT } else { TIMEOUT };
    let result = match &req.post {
        None => agent
            .get(target.as_str())
            .config()
            .timeout_global(limit)
            .timeout_connect(TIMEOUT)
            .timeout_recv_response(TIMEOUT)
            .timeout_per_read(TIMEOUT)
            .build()
            .header("Accept", accept)
            .header("Accept-Language", lang)
            .call(),
        Some(fields) => agent
            .post(target.as_str())
            .config()
            .timeout_global(limit)
            .timeout_connect(TIMEOUT)
            .timeout_recv_response(TIMEOUT)
            .timeout_per_read(TIMEOUT)
            .build()
            .header("Accept", accept)
            .header("Accept-Language", lang)
            .send_form(fields.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
    };
    let mut res = result.map_err(|e| format!("Stránku se nepodařilo načíst: {e}"))?;

    let mut url = Url::parse(&res.get_uri().to_string()).unwrap_or(target);
    if url.fragment().is_none() {
        url.set_fragment(req.url.fragment());
    }
    let status = res.status().as_u16();
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mime = mime_of(&content_type);
    if is_image(&mime) {
        return Ok(Response { html: image_page(&url), url, status, pdf: None });
    }
    if !is_textual(&mime) {
        let pdf = is_pdf(&mime, &url).then(|| {
            let wanted = documents && status < 400;
            // Když se stažení nepovede, zbývá otevřít adresu ve výchozí aplikaci.
            let body = wanted.then(|| read_body(res.body_mut(), MAX_PDF, cancel).ok());
            body.flatten().unwrap_or_default()
        });
        return Ok(Response { html: binary_notice(&url, &mime), url, status, pdf });
    }
    let body = read_body(res.body_mut(), MAX_BODY, cancel).map_err(|e| format!("Chyba při stahování: {e}"))?;
    Ok(Response { html: to_html(&body, &content_type, &url), url, status, pdf: None })
}

/// Čte po částech, aby šlo stahování kdykoli zrušit. Zahozením odpovědi se pak spojení zavře.
fn read_body(body: &mut ureq::Body, limit: u64, cancel: &AtomicBool) -> Result<Vec<u8>, ureq::Error> {
    let mut reader = body.with_config().limit(limit).reader();
    let (mut data, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    while !cancel.load(Ordering::Relaxed) {
        match reader.read(&mut part) {
            Ok(0) => return Ok(data),
            Ok(n) => data.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::Error::other("načítání zrušeno").into())
}

fn fetch_file(url: &Url) -> Result<Response, String> {
    let path = url.to_file_path().map_err(|_| "Neplatná cesta k souboru".to_string())?;
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = std::fs::metadata(&path).map_err(err)?;
    if !meta.is_file() {
        return Err(format!("{} není soubor", path.display()));
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp") {
        return Ok(Response { url: url.clone(), status: 200, html: image_page(url), pdf: None });
    }
    if extension == "pdf" {
        let html = binary_notice(url, "application/pdf");
        return Ok(Response { url: url.clone(), status: 200, html, pdf: Some(Vec::new()) });
    }
    if meta.len() > MAX_BODY {
        return Err("Soubor je příliš velký (limit 10 MB)".into());
    }
    let body = std::fs::read(&path).map_err(err)?;
    let is_html = matches!(extension.as_str(), "html" | "htm" | "xhtml");
    let content_type = if is_html { "text/html" } else { "text/plain" };
    Ok(Response { url: url.clone(), status: 200, html: to_html(&body, content_type, url), pdf: None })
}

fn is_image(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

/// Samotný obrázek se zobrazí jako stránka, která ho obsahuje.
fn image_page(url: &Url) -> String {
    let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    let name = escape(if name.is_empty() { "Obrázek" } else { &name });
    format!("<title>{name}</title><img src=\"{}\" alt=\"{name}\">", escape(url.as_str()))
}

/// Logo na domovskou stránku.
const LOGO: &[u8] = include_bytes!("../assets/logo-8bit.png");
/// Nápis v záhlaví README.
const WORDMARK: &[u8] = include_bytes!("../assets/logo-8bit-napis.png");

/// Stáhne obrázek. Při jakékoli chybě vrátí `None` a na stránce zůstane popisek.
pub fn fetch_image(agent: &ureq::Agent, url: &Url, referer: Option<&str>) -> Option<Vec<u8>> {
    match url.as_str() {
        "about:logo" => return Some(LOGO.to_vec()),
        "about:napis" => return Some(WORDMARK.to_vec()),
        _ => {}
    }
    if url.scheme() == "file" {
        let path = url.to_file_path().ok()?;
        let meta = std::fs::metadata(&path).ok()?;
        return if meta.is_file() && meta.len() <= MAX_BODY { std::fs::read(path).ok() } else { None };
    }
    let mut request = agent.get(url.as_str()).header("Accept", "image/webp,image/png,image/jpeg,image/gif;q=0.8");
    if let Some(referer) = referer {
        request = request.header("Referer", referer);
    }
    let mut res = request.call().ok()?;
    if !res.status().is_success() {
        return None;
    }
    res.body_mut().with_config().limit(MAX_BODY).read_to_vec().ok()
}

fn mime_of(content_type: &str) -> String {
    content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

fn is_html(mime: &str) -> bool {
    matches!(mime, "" | "text/html" | "application/xhtml+xml")
}

/// Rozhoduje typ od serveru. Adresa s příponou může být i běžná stránka o souboru, třeba na Wikipedii.
fn is_pdf(mime: &str, url: &Url) -> bool {
    let generic = matches!(mime, "application/octet-stream" | "binary/octet-stream" | "application/x-download");
    matches!(mime, "application/pdf" | "application/x-pdf") || generic && url.path().to_ascii_lowercase().ends_with(".pdf")
}

fn is_textual(mime: &str) -> bool {
    is_html(mime)
        || mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+xml") && mime != "image/svg+xml"
        || matches!(mime, "application/json" | "application/xml" | "application/javascript")
}

fn to_html(body: &[u8], content_type: &str, url: &Url) -> String {
    let text = decode(body, content_type, url);
    if is_html(&mime_of(content_type)) {
        text
    } else {
        // Parser zahodí první nový řádek v <pre>, proto ho přidáváme navíc.
        format!("<pre>\n{}</pre>", escape(&text))
    }
}

fn binary_notice(url: &Url, mime: &str) -> String {
    format!(
        "<title>Netextový obsah</title><h1>Netextový obsah</h1>\
         <p>Typ <b>{}</b> neumím v terminálu zobrazit.</p>\
         <p>Klávesou <b>o</b> ho otevřeš ve výchozí aplikaci: {}</p>",
        escape(mime),
        escape(url.as_str())
    )
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Určí kódování: BOM, hlavička, `<meta>`, platné UTF-8, a nakonec odhad podle domény.
fn decode(body: &[u8], content_type: &str, url: &Url) -> String {
    let enc = Encoding::for_bom(body)
        .map(|(e, _)| e)
        .or_else(|| charset_label(content_type).and_then(|l| Encoding::for_label(l.as_bytes())))
        .or_else(|| {
            let head = String::from_utf8_lossy(&body[..body.len().min(4096)]).into_owned();
            charset_label(&head).and_then(|l| Encoding::for_label(l.as_bytes()))
        })
        .unwrap_or_else(|| {
            let host = url.host_str().unwrap_or("");
            if std::str::from_utf8(body).is_ok() {
                UTF_8
            } else if host.ends_with(".cz") || host.ends_with(".sk") {
                WINDOWS_1250
            } else {
                WINDOWS_1252
            }
        });
    enc.decode(body).0.into_owned()
}

fn charset_label(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let rest = &lower[lower.find("charset=")? + "charset=".len()..];
    let label: String = rest
        .trim_start_matches(['"', '\'', ' '])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-_:.".contains(*c))
        .collect();
    (!label.is_empty()).then_some(label)
}

/// Vstup z příkazové řádky. Na rozdíl od adresního řádku má přednost existující soubor, i když vypadá jako adresa.
pub fn parse_argument(input: &str) -> Option<Url> {
    if Path::new(input).is_file() { file_url(Path::new(input)) } else { parse_input(input) }
}

fn file_url(path: &Path) -> Option<Url> {
    let url = Url::from_file_path(std::path::absolute(path).ok()?).ok()?;
    // Teprve parser z cesty odstraní „..“, jinak by měl tentýž soubor víc adres.
    Url::parse(url.as_str()).ok()
}

/// Vstup z adresního řádku: adresa, cesta k souboru, nebo hledaný výraz.
pub fn parse_input(input: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if ["/", "./", "../", "~/"].iter().any(|p| input.starts_with(p)) {
        return match input.strip_prefix("~/") {
            Some(rest) => file_url(&directories::BaseDirs::new()?.home_dir().join(rest)),
            None => file_url(Path::new(input)),
        };
    }
    if (input.contains("://") || input.starts_with("about:"))
        && let Ok(u) = Url::parse(input)
    {
        return Some(u);
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    let local = name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok();
    let looks_like_host = local || name.contains('.') && !name.starts_with('.') && !name.ends_with('.');
    if !input.contains(char::is_whitespace) && looks_like_host {
        let scheme = if local { "http" } else { "https" };
        if let Ok(u) = Url::parse(&format!("{scheme}://{input}")) {
            return Some(u);
        }
    }
    Url::parse_with_params("https://html.duckduckgo.com/html/", [("q", input)]).ok()
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;

    use super::*;

    fn dec(body: &[u8], ct: &str, url: &str) -> String {
        decode(body, ct, &Url::parse(url).unwrap())
    }

    #[test]
    fn decodes_czech_encodings() {
        let (b, _, _) = WINDOWS_1250.encode("Příliš žluťoučký kůň");
        assert_eq!(dec(&b, "text/html; charset=windows-1250", "http://a.com"), "Příliš žluťoučký kůň");
        assert_eq!(dec(&b, "text/html", "http://a.cz"), "Příliš žluťoučký kůň");
        assert_eq!(dec("kůň".as_bytes(), "", "http://a.cz"), "kůň");
        let mut page = b"<meta charset=\"iso-8859-2\">".to_vec();
        page.push(0xb9);
        assert!(dec(&page, "text/html", "http://a.com").ends_with('š'));
    }

    #[test]
    fn address_bar() {
        let p = |s| parse_input(s).unwrap().to_string();
        assert_eq!(p("example.com/a"), "https://example.com/a");
        assert_eq!(p("localhost:8000"), "http://localhost:8000/");
        assert_eq!(p("http://x.cz"), "http://x.cz/");
        assert_eq!(p("kde je kůň"), "https://html.duckduckgo.com/html/?q=kde+je+k%C5%AF%C5%88");
        assert_eq!(p("rust"), "https://html.duckduckgo.com/html/?q=rust");
        assert_eq!(p("/tmp/a.html"), "file:///tmp/a.html");
        assert!(parse_input("  ").is_none());
        // Cesta se nesmí odeslat do vyhledávače.
        let parent = p("../a b.html");
        assert!(parent.starts_with("file:///") && parent.ends_with("/a%20b.html") && !parent.contains(".."), "{parent}");
        assert_eq!(p("Cargo.toml"), "https://cargo.toml/");
    }

    #[test]
    fn argument_prefers_existing_file() {
        // Testy běží ve složce projektu.
        let p = |s| parse_argument(s).unwrap();
        for name in ["Cargo.toml", "src/main.rs"] {
            assert_eq!(p(name).to_file_path().unwrap(), std::path::absolute(name).unwrap());
        }
        assert_eq!(p("chybi.toml").as_str(), "https://chybi.toml/");
        // Složka není soubor.
        assert_eq!(p("src").as_str(), "https://html.duckduckgo.com/html/?q=src");
        assert!(parse_argument("").is_none());
    }

    /// Server posílá data, dokud druhá strana nezavře spojení. Vrací, kolik jich odeslal.
    fn endless(mime: &'static str, cancel: Arc<AtomicBool>) -> (Url, std::thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]).unwrap();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {MAX_BODY}\r\n\r\n").unwrap();
            let mut sent = 0;
            while sent < MAX_BODY as usize && stream.write_all(&[b'x'; 1024]).is_ok() {
                sent += 1024;
                if sent == 256 * 1024 {
                    cancel.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_micros(100));
            }
            sent
        });
        (url, server)
    }

    #[test]
    fn cancel_stops_download() {
        for mime in ["application/pdf", "text/html"] {
            let cancel = Arc::new(AtomicBool::new(false));
            let (url, server) = endless(mime, cancel.clone());
            let result = fetch(&agent(), &Request::get(url), true, &cancel);
            assert!(result.map_or(true, |r| r.pdf.is_some_and(|data| data.is_empty())), "{mime}");
            assert!(server.join().unwrap() < MAX_BODY as usize, "{mime}: server odeslal všechno");
        }
    }

    #[test]
    fn recognizes_pdf() {
        let check = |mime, url| is_pdf(mime, &Url::parse(url).unwrap());
        assert!(check("application/pdf", "https://a.com/pdf/1234"));
        assert!(check("application/octet-stream", "https://a.com/A.PDF?x=1"));
        assert!(!check("application/octet-stream", "https://a.com/a.zip"));
        assert!(!check("text/html", "https://a.com/Soubor:a.pdf"));
    }

    #[test]
    fn plain_text_is_escaped() {
        let u = Url::parse("http://a.com").unwrap();
        assert_eq!(to_html(b"<b>&", "text/plain", &u), "<pre>\n&lt;b&gt;&amp;</pre>");
    }
}
