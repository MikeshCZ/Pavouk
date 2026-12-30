//! Interaktivní rozhraní: historie, ovládání a kreslení.

use std::ffi::OsStr;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use pulldown_cmark::{Options, Parser};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode,
    KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType, Clear, Widget};
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::sliced::{SignedPosition, SlicedImage};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use url::Url;

use crate::clipboard;
use crate::cookies::{self, Cookies};
use crate::images::{self, Show, Sizes, Store};
use crate::js;
use crate::net::{self, Request, Response, escape};
use crate::page::{Kind, Page, clean};
use crate::player::{self, Playback, Window};
use crate::reader::{self, Article};
use crate::render::{Item, Layout, Line, Media, line_text, render, truecolor};
use crate::settings::{Setting, Settings};
use crate::youtube;

const TEXT_WIDTH: u16 = 100;
/// V režimu čtení jsou řádky kratší, lépe se sledují očima.
const READER_WIDTH: usize = 76;
/// Od téhle výšky terminálu má lišta panelů vlastní rámeček.
const FRAMED_TABS: u16 = 16;
/// Dočasná barva rámečků, kterou `tint` po nakreslení nahradí přechodem.
const FRAME: Style = Style::new().fg(Color::Magenta);
/// Odstíny pavouka z loga, od levého horního rohu k pravému dolnímu.
const PURPLE: [(u8, u8, u8); 4] = [(0xc0, 0x84, 0xfc), (0xa8, 0x55, 0xf7), (0x93, 0x33, 0xea), (0x6b, 0x21, 0xa8)];
/// Nejbližší barvy pro terminály, které umí jen 256 barev.
const PURPLE_256: [u8; 4] = [141, 135, 93, 55];
const MAX_HISTORY: usize = 30;
const MAX_CLOSED: usize = 10;
/// Příkaz, který otevře adresu ve výchozí aplikaci.
const OPENER: &str = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };

const HELP: &str = "<title>Nápověda</title><h1>Nápověda</h1>
<table><tr><th>Klávesa<th>Akce
<tr><td>?, F1<td>tato nápověda
<tr><td>o, :, Ctrl+L<td>zadat adresu nebo výraz, který se vyhledá přes DuckDuckGo
<tr><td>e<td>upravit současnou adresu
<tr><td>j k, šipky, kolečko<td>posun po řádcích
<tr><td>mezerník, PgDn, PgUp, Ctrl+F, Ctrl+B<td>posun po stránkách
<tr><td>d u, Ctrl+D, Ctrl+U<td>posun po půlstránkách
<tr><td>gg G, Home, End<td>začátek a konec stránky
<tr><td>m<td>přeskočit na hlavní obsah
<tr><td>zr<td>režim čtení: jen článek bez okolí stránky, platí i pro další stránky
<tr><td>Tab, Shift+Tab<td>další a předchozí odkaz nebo pole
<tr><td>Enter, kliknutí<td>otevřít odkaz, upravit pole, stisknout tlačítko, přehrát zvuk nebo video
<tr><td>i<td>psát do vybraného textového pole, jinak do prvního na stránce
<tr><td>f<td>očíslovat odkazy na obrazovce a vybrat číslem
<tr><td>O, t, Ctrl+T<td>nový panel
<tr><td>F, T, prostřední tlačítko<td>otevřít odkaz v novém panelu na pozadí (F číslem, T vybraný)
<tr><td>gT gt, čárka a tečka<td>předchozí a další panel (také Ctrl+PgUp a PgDn, Alt+číslo, myš)
<tr><td>x, Ctrl+W<td>zavřít panel
<tr><td>X<td>vrátit zavřený panel
<tr><td>s<td>odeslat formulář s vybraným polem
<tr><td>H L, h l, ← →, Backspace<td>zpět a vpřed
<tr><td>r<td>načíst znovu
<tr><td>J<td>načíst stránku přes Firefox i s JavaScriptem
<tr><td>zi<td>obrázky zapnuté, složené ze znaků, nebo vypnuté
<tr><td>/ n N<td>hledat na stránce, další a předchozí výskyt
<tr><td>b B<td>přidat či odebrat záložku, seznam záložek
<tr><td>gh<td>domovská stránka
<tr><td>S<td>nastavení, která na rozdíl od kláves platí i po dalším spuštění
<tr><td>yy<td>zkopírovat adresu stránky do schránky
<tr><td>gx<td>otevřít odkaz, zvuk, video, PDF nebo celou stránku ve výchozí aplikaci
<tr><td>C C<td>smazat všechny uložené cookies (druhý stisk potvrzuje)
<tr><td>zw<td>přepnout šířku textu
<tr><td>Esc<td>zrušit načítání nebo výběr
<tr><td>q, :q, Ctrl+C<td>konec
</table><p>Další stránky: <a href='about:readme'>README</a>, <a href='about:style'>ukázka stylů a prvků</a>,
<a href='about:license'>licence</a></p><p>Text z terminálu vybereš myší se Shiftem, na macOS v iTerm2 s klávesou Option a v Terminálu s Fn.</p>";

/// Jak se mají stránky zobrazovat.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    width: usize,
    reader_width: usize,
    reader: bool,
}

/// Vnitřní stránky, které nezávisí na stavu programu, takže je umí vypsat i `--dump`.
pub fn static_page(name: &str) -> Option<String> {
    Some(match name {
        "help" => HELP.to_string(),
        // Ukázka všeho, co umí `render` zobrazit.
        "style" => include_str!("style.html").to_string(),
        "readme" => readme(),
        "license" => license(),
        "blank" => "<title>Nový panel</title>".to_string(),
        _ => return None,
    })
}

/// Licence Pavouka i všech knihoven v něm. Program se šíří bez dalších souborů, takže tu musí být všechno.
fn license() -> String {
    format!(
        "<title>Licence</title><h1>Licence</h1>
        <p>Pavouk {} – textový prohlížeč webu do terminálu<br>Copyright (C) 2026 Michal Šára</p>
        <p>Pavouk je svobodný software: můžeš ho šířit a upravovat podle licence GNU GPL verze 3. Je poskytován
        bez jakékoli záruky. Zdrojový kód je na <a href='{url}'>{url}</a>.</p>
        <p>Přejít na: <a href='#gpl'>GNU GPL verze 3</a>, <a href='#knihovny'>použité knihovny</a>.</p>
        <h2 id=gpl>GNU GPL verze 3</h2><pre>\n{}</pre>
        <h2 id=knihovny>Použité knihovny</h2>
        <p>Program obsahuje tyto knihovny jiných autorů. Zdrojový kód každé z nich najdeš pod odkazem.</p>{}",
        env!("CARGO_PKG_VERSION"),
        escape(include_str!("../LICENSE")),
        include_str!(concat!(env!("OUT_DIR"), "/licenses.html")),
        url = env!("CARGO_PKG_REPOSITORY"),
    )
}

/// README zabalené v programu. Soubory z repozitáře nahradí jejich zabalené podoby.
fn readme() -> String {
    let text = include_str!("../README.md");
    // Snímky obrazovky v programu nejsou a kdo čte README tady, vidí Pavouka na vlastní oči.
    let (before, rest) = text.split_once("## Ukázky\n").unwrap_or((text, ""));
    let after = rest.find("\n## ").map_or("", |at| &rest[at + 1..]);
    let text = format!("{before}{after}")
        .replace("assets/logo-8bit-napis.png", "about:napis")
        .replace("](LICENSE)", "](about:license)");
    let mut html = String::from("<title>README</title>");
    pulldown_cmark::html::push_html(&mut html, Parser::new_ext(&text, Options::ENABLE_TABLES));
    html
}

struct View {
    page: Page,
    layout: Layout,
    look: Look,
    /// Článek nalezený v režimu čtení. Bez něj se zobrazuje celá stránka.
    article: Option<Article>,
    width: usize,
    /// Verze úložiště obrázků, se kterou rozvržení vzniklo.
    images: u64,
    scroll: usize,
    focus: Option<usize>,
}

impl View {
    fn new(page: Page, look: Look, images: &Store) -> Self {
        let article = find_article(&page, look);
        let width = if article.is_some() { look.reader_width } else { look.width };
        let layout = lay_out(&page, width, images, article.as_ref());
        Self { page, layout, look, article, width, images: images.version, scroll: 0, focus: None }
    }

    fn relayout(&mut self, look: Look, images: &Store) {
        let before = self.article.is_some();
        if look.reader != self.look.reader {
            self.article = find_article(&self.page, look);
        }
        self.look = look;
        let width = if self.article.is_some() { look.reader_width } else { look.width };
        let old = std::mem::replace(&mut self.layout, lay_out(&self.page, width, images, self.article.as_ref()));
        self.images = images.version;
        if before != self.article.is_some() {
            // Prvky se přečíslovaly, místo ke čtení se proto hledá podle textu.
            self.focus = None;
            self.scroll = same_place(&old, self.scroll, &self.layout);
            self.width = width;
            return;
        }
        if width != self.width {
            self.scroll = self.scroll * self.layout.lines.len() / old.lines.len().max(1);
            self.width = width;
            return;
        }
        // Obrázky dotažené nad obrazovkou nesmí odsunout to, co uživatel právě čte.
        // Prvky se číslují pořád stejně, takže se drží prvního od horního okraje.
        let pairs = old.positions.iter().zip(&self.layout.positions);
        let anchor = pairs
            .filter_map(|(a, b)| Some((a.as_ref()?.0, b.as_ref()?.0)))
            .find(|(before, _)| *before >= self.scroll);
        if let Some((before, now)) = anchor.filter(|_| self.scroll > 0) {
            self.scroll = (self.scroll + now).saturating_sub(before);
        }
    }

    fn anchor(&self, fragment: &str) -> Option<usize> {
        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        self.layout.anchors.get(fragment).or_else(|| self.layout.anchors.get(&*decoded)).copied()
    }

    fn focused_field(&self) -> Option<usize> {
        match self.layout.items[self.focus?] {
            Item::Field(i) => Some(i),
            Item::Link(_) | Item::Media { .. } => None,
        }
    }
}

fn find_article(page: &Page, look: Look) -> Option<Article> {
    if look.reader && page.url.scheme() != "about" { reader::extract(page) } else { None }
}

/// Řádek nového rozvržení se stejným textem, jaký byl ve starém na řádku `scroll`.
fn same_place(old: &Layout, scroll: usize, new: &Layout) -> usize {
    let words = |layout: &Layout, from: usize| -> Vec<(usize, String)> {
        let lines = layout.lines.iter().enumerate().skip(from);
        let split = |(y, line)| {
            let words: Vec<_> = line_text(line).split_whitespace().map(|w| (y, w.to_string())).collect();
            words
        };
        // Čáry rámečků a odrážky se mohou lišit.
        lines.flat_map(split).filter(|(_, w)| w.chars().any(char::is_alphanumeric)).collect()
    };
    if scroll == 0 {
        return 0;
    }
    let (wanted, all) = (words(old, scroll), words(new, 0));
    // Začátek obrazovky mohl být v okolí článku, tak se zkouší i text pod ním.
    let samples = wanted.windows(6).take(400);
    let same = |a: &[(usize, String)], b: &[(usize, String)]| a.iter().zip(b).all(|(a, b)| a.1 == b.1);
    samples.filter_map(|s| all.windows(6).find(|w| same(s, w))).map(|w| w[0].0).next().unwrap_or(0)
}

fn lay_out(page: &Page, width: usize, images: &Store, article: Option<&Article>) -> Layout {
    let lookup = |url: &Url| images.known(url);
    let sizes = Sizes { font: images.font(), lookup: &lookup };
    render(page, width, (images.show != Show::Nothing).then_some(&sizes), true, article)
}

/// Co se má stát se současnou stránkou, až dorazí nová.
#[derive(Clone, Copy, PartialEq)]
enum Nav {
    Push,
    Replace,
}

struct Loading {
    id: u64,
    request: Request,
    nav: Nav,
    since: Instant,
    cancel: Arc<AtomicBool>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Tab {
    view: View,
    back: Vec<View>,
    forward: Vec<View>,
    loading: Option<Loading>,
}

impl Tab {
    fn new(view: View) -> Self {
        Self { view, back: Vec::new(), forward: Vec::new(), loading: None }
    }

    fn show(&mut self, page: Page, nav: Nav, look: Look, images: &Store) {
        let same = nav == Nav::Replace && page.url == self.view.page.url;
        let scroll = self.view.scroll;
        let old = std::mem::replace(&mut self.view, View::new(page, look, images));
        if nav == Nav::Push {
            self.back.push(old);
            if self.back.len() > MAX_HISTORY {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        if same {
            self.view.scroll = scroll;
        } else if let Some(line) = self.view.page.url.fragment().and_then(|f| self.view.anchor(f)) {
            self.view.scroll = line;
        }
    }

    fn title(&self) -> &str {
        match &self.loading {
            Some(l) => l.request.url.host_str().unwrap_or("Načítám"),
            None if self.view.page.title.is_empty() => self.view.page.url.as_str(),
            None => &self.view.page.title,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PromptKind {
    Address,
    /// Adresa zadaná po dvojtečce. Na rozdíl od ostatních rozumí i `q`.
    Command,
    NewTab,
    Search,
    Field(usize),
}

struct Prompt {
    kind: PromptKind,
    text: Vec<char>,
    cursor: usize,
}

enum Mode {
    Normal,
    /// Čeká se na druhou klávesu zkratky, která začíná tímto písmenem.
    Prefix(char),
    Prompt(Prompt),
    Hints { typed: String, new_tab: bool },
    Select { field: usize, index: usize },
    Settings { index: usize },
}

struct App {
    agent: ureq::Agent,
    images: Store,
    cookies: Cookies,
    /// Smazání cookies čeká na potvrzení druhým stiskem.
    clearing: bool,
    /// Opakované odeslání formuláře čeká na potvrzení druhým stiskem.
    resending: bool,
    /// Panel na obrazovce. V `tabs` je na jeho místě `None`.
    tab: Tab,
    tabs: Vec<Option<Tab>>,
    current: usize,
    closed: Vec<Tab>,
    mode: Mode,
    message: Option<String>,
    /// Vzniká až při prvním použití. Musí být až za panely, aby se při ukončení nejdřív zrušilo načítání.
    firefox: Option<js::Worker>,
    seq: u64,
    tx: Sender<(u64, Result<Response, String>)>,
    rx: Receiver<(u64, Result<Response, String>)>,
    search: String,
    bookmarks: Bookmarks,
    settings: Settings,
    wide: bool,
    reader: bool,
    /// Video skládat vždy ze znaků.
    text_video: bool,
    /// Oblast s textem stránky při posledním kreslení.
    area: Rect,
    /// Řádek s panely při posledním kreslení, prázdný při jediném panelu.
    tab_row: Rect,
    /// Terminál umí 24bitové barvy.
    truecolor: bool,
    /// Terminál umí číst snímky videa ze sdílené paměti.
    shared_memory: bool,
    /// Překreslit celý terminál. Po obrázcích by jinak u písem se spřežkami mohly zůstat zbytky.
    redraw: bool,
    /// Přehrávání, které spustí hlavní smyčka. Potřebuje pro sebe celý terminál.
    playback: Option<Playback>,
    quit: bool,
}

pub fn run(url: Option<Url>, reader: bool) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other("Pavouk potřebuje terminál. Do souboru nebo roury vypíše stránku s přepínačem --dump"));
    }
    let mut terminal = ratatui::try_init().map_err(|e| {
        let _ = ratatui::try_restore();
        io::Error::other(format!("Terminál se nepodařilo připravit: {e}"))
    })?;
    // Dotaz na grafiku musí proběhnout dřív, než začneme číst klávesy.
    let picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    let shared_memory = shares_memory(&picker);
    // Ratatui při pádu obnoví terminál, ale o myši a vkládání neví.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if images::guarded() {
            return;
        }
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        hook(info);
    }));
    let _ = execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste);

    let result = (|| {
        let size = terminal.size()?;
        let mut app = App::new(Rect::new(1, 1, size.width.saturating_sub(2), size.height.saturating_sub(2)), picker);
        app.reader |= reader;
        app.shared_memory = shared_memory;
        if let Some(url) = url {
            // Navigace zprávu smaže, varování o cookies a záložkách ale musí být vidět.
            let warning = app.message.take();
            app.navigate(Request::get(url), Nav::Replace);
            app.message = app.message.take().or(warning);
        }
        while !app.quit {
            if std::mem::take(&mut app.redraw) {
                terminal.clear()?;
            }
            terminal.draw(|f| app.draw(f))?;
            let wait = if app.playback.is_some() {
                0
            } else if app.tabs().any(|t| t.loading.is_some()) || app.images.busy() { 80 } else { 1000 };
            if event::poll(Duration::from_millis(wait))? {
                app.event(event::read()?);
                while !app.quit && app.playback.is_none() && event::poll(Duration::ZERO)? {
                    app.event(event::read()?);
                }
            }
            while let Ok((id, result)) = app.rx.try_recv() {
                app.loaded(id, result);
            }
            // Rámeček musí být na obrazovce dřív, než do něj mpv začne kreslit.
            if app.playback.as_ref().is_some_and(|p| p.window.is_some()) {
                terminal.draw(|f| app.draw(f))?;
            }
            // Až po doručení odpovědí, ať stažený dokument nečeká na další událost.
            if let Some(playback) = app.playback.take() {
                app.message = player::play(&playback).err();
                app.images.forget_sent();
                app.redraw = true;
            }
            app.images.collect();
            app.fit();
        }
        // Terminál se teprve obnoví, chybu pak vypíše main.
        app.cookies.save(&app.agent).map_err(|e| io::Error::other(format!("Cookies se nepodařilo uložit: {e}")))
    })();
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    result
}

/// Zeptá se terminálu, jestli umí číst obrázky ze sdílené paměti. Přes SSH například nemůže.
/// Ptá se zvlášť, aby ji nepoužily i obrázky stránky: co by se nestihlo vykreslit, zůstalo by v ní viset.
fn shares_memory(picker: &Picker) -> bool {
    if picker.protocol_type() != ProtocolType::Kitty {
        return false;
    }
    let probe = QueryStdioOptions { kitty_shared_memory_object: QueryStdioOptions::probe_kitty_smo(), ..Default::default() };
    Picker::from_query_stdio_with_options(probe).is_ok_and(|p| p.capabilities().contains(&Capability::KittySharedMemory))
}

fn internal_page(url: Url, bookmarks: &Bookmarks) -> Option<Page> {
    let html = match url.path() {
        "home" => format!(
            "<title>Pavouk</title><img src='about:logo' width=180 alt=''><h1>Pavouk <x-right>v{}</x-right></h1>
            <form action='https://html.duckduckgo.com/html/'><input name=q size=40 placeholder='Hledat na webu'>
            <input type=submit value=Hledat></form>
            <p><b>:</b> adresa &nbsp; <b>f</b> výběr odkazu &nbsp; <b>/</b> hledání na stránce &nbsp; <b>q</b> konec<br>
            <b>g</b> přejít… &nbsp; <b>z</b> zobrazení… &nbsp; <b>S</b> nastavení &nbsp; <a href='about:help'>Nápověda (?)</a></p>
            <fieldset><legend>Záložky</legend>{}</fieldset>",
            env!("CARGO_PKG_VERSION"),
            bookmarks.html()
        ),
        "bookmarks" => format!("<title>Záložky</title><fieldset><legend>Záložky</legend>{}</fieldset>", bookmarks.html()),
        name => static_page(name)?,
    };
    Some(Page::new(Request::get(url.clone()), Response { url, status: 200, html, pdf: None }))
}

fn error_page(request: Request, error: &str) -> Page {
    let html = format!(
        "<title>Chyba</title><h1>Stránku se nepodařilo načíst</h1><p>{}</p><p>{}</p>
        <p>Klávesou <b>r</b> to zkusíš znovu.</p>",
        escape(request.url.as_str()),
        escape(error)
    );
    let url = request.url.clone();
    Page::new(request, Response { url, status: 0, html, pdf: None })
}

fn about(name: &str) -> Request {
    Request::get(Url::parse(&format!("about:{name}")).expect("platná vnitřní adresa"))
}

impl App {
    fn new(area: Rect, picker: Picker) -> Self {
        let dirs = directories::ProjectDirs::from("", "", "pavouk");
        let data = |name: &str| dirs.as_ref().map(|d| d.data_dir().join(name));
        let (bookmarks, bookmarks_warning) = Bookmarks::load(data("bookmarks.tsv"));
        let page = internal_page(about("home").url, &bookmarks).expect("domovská stránka existuje");
        let (tx, rx) = channel();
        let agent = net::agent();
        let (settings, settings_warning) = Settings::load(dirs.as_ref().map(|d| d.config_dir().join("settings.json")));
        let mut images = Store::new(picker, agent.clone());
        images.show = Show::ALL[settings.get(Setting::Images)];
        let on = |setting| settings.get(setting) == 1;
        let (cookies, cookies_warning) = Cookies::load(data("cookies.json"), &agent);
        let message = [bookmarks_warning, cookies_warning, settings_warning].into_iter().flatten().reduce(|a, b| format!("{a}. {b}"));
        let mut app = Self {
            agent,
            tab: Tab::new(View::new(page, Look { width: 80, reader_width: 80, reader: false }, &images)),
            tabs: vec![None],
            current: 0,
            closed: Vec::new(),
            images,
            cookies,
            clearing: false,
            resending: false,
            mode: Mode::Normal,
            message,
            firefox: None,
            seq: 0,
            tx,
            rx,
            search: String::new(),
            bookmarks,
            wide: on(Setting::Wide),
            reader: on(Setting::Reader),
            text_video: on(Setting::TextVideo),
            settings,
            area,
            tab_row: Rect::ZERO,
            truecolor: truecolor(),
            shared_memory: false,
            redraw: false,
            playback: None,
            quit: false,
        };
        app.fit();
        app
    }

    // ---- navigace ----

    fn navigate(&mut self, request: Request, nav: Nav) {
        self.message = None;
        if request.url.scheme() == "about" {
            self.tab.loading = None;
            if net::has_pdf_extension(&request.url) {
                return self.view_document(&request.url, &[]);
            }
            match internal_page(request.url, &self.bookmarks) {
                Some(page) => self.show(page, nav),
                None => self.message = Some("Taková vnitřní stránka není".into()),
            }
            return;
        }
        self.tab.loading = Some(self.start(request, nav, false));
    }

    /// Spustí načítání na pozadí. Zahozením výsledku se zruší.
    fn start(&mut self, request: Request, nav: Nav, background: bool) -> Loading {
        // Dokument z panelu na pozadí by se neměl kde ukázat, tak se ani nestahuje.
        let documents = !background && player::available(Media::Document, self.images.protocol_type());
        self.seq += 1;
        let (id, agent, tx, req) = (self.seq, self.agent.clone(), self.tx.clone(), request.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        if request.js {
            let reply = Box::new(move |result| {
                let _ = tx.send((id, result));
            });
            self.firefox.get_or_insert_with(js::Worker::new).load(req.url, cancel.clone(), reply);
        } else {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                let _ = tx.send((id, net::fetch(&agent, &req, documents, &cancel)));
            });
        }
        Loading { id, request, nav, since: Instant::now(), cancel }
    }

    fn loaded(&mut self, id: u64, result: Result<Response, String>) {
        // Odpovědi zrušených požadavků se zahodí.
        let Some(loading) = self.tab.loading.take_if(|l| l.id == id) else {
            return self.loaded_in_background(id, result);
        };
        self.save_cookies();
        match result {
            Ok(mut res) => {
                let status = res.status;
                let pdf = res.pdf.take().filter(|_| status < 400);
                // Adresa bez obsahu nestačí, když dokument vznikl až odesláním formuláře. Pak zůstane upozornění.
                let usable = pdf.filter(|data| !data.is_empty() || loading.request.post.is_none());
                let document = usable.map(|data| (res.url.clone(), data));
                // Současná stránka zůstane, jen prázdný panel dostane upozornění s adresou.
                if document.is_none() || self.tab.view.page.url.as_str() == "about:blank" {
                    self.show(Page::new(loading.request.clone(), res), loading.nav);
                }
                if let Some((url, data)) = document {
                    self.view_document(&url, &data);
                } else if status >= 400 {
                    self.message = Some(format!("Server odpověděl chybou {status}"));
                }
            }
            Err(e) if self.tab.view.page.url.as_str() == "about:blank" => {
                self.show(error_page(loading.request.clone(), &e), Nav::Replace);
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn loaded_in_background(&mut self, id: u64, result: Result<Response, String>) {
        let look = self.look();
        let waiting = |t: &&mut Tab| t.loading.as_ref().is_some_and(|l| l.id == id);
        let Some(tab) = self.tabs.iter_mut().flatten().find(waiting) else { return };
        let Some(loading) = tab.loading.take() else { return };
        let request = loading.request.clone();
        match result {
            Ok(res) => tab.show(Page::new(request, res), loading.nav, look, &self.images),
            Err(e) => tab.show(error_page(request, &e), loading.nav, look, &self.images),
        }
        self.save_cookies();
    }

    fn save_cookies(&mut self) {
        if let Err(e) = self.cookies.save(&self.agent) {
            self.message = Some(format!("Cookies se nepodařilo uložit: {e}"));
        }
    }

    // ---- panely ----

    fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().map(|t| t.as_ref().unwrap_or(&self.tab))
    }

    fn open_tab(&mut self, request: Request, background: bool) {
        self.message = None;
        // Ukázkové PDF není stránka, panel by zůstal prázdný.
        if request.url.scheme() == "about" && net::has_pdf_extension(&request.url) {
            return self.view_document(&request.url, &[]);
        }
        let internal = internal_page(request.url.clone(), &self.bookmarks);
        let external = internal.is_none();
        let blank = || internal_page(about("blank").url, &self.bookmarks).expect("prázdná stránka existuje");
        let page = internal.unwrap_or_else(blank);
        let mut tab = Tab::new(View::new(page, self.look(), &self.images));
        if external {
            tab.loading = Some(self.start(request, Nav::Replace, background));
        }
        self.add_tab(tab, background);
    }

    fn add_tab(&mut self, tab: Tab, background: bool) {
        self.tabs.push(Some(tab));
        if background {
            self.message = Some(format!("Otevřeno v panelu {}", self.tabs.len()));
        } else {
            self.switch(self.tabs.len() - 1);
        }
    }

    fn switch(&mut self, to: usize) {
        let Some(next) = self.tabs.get_mut(to).and_then(Option::take) else { return };
        let old = self.activate_tab(next);
        self.tabs[self.current] = Some(old);
        self.current = to;
    }

    /// Vymění panel na obrazovce a vrátí ten předchozí.
    fn activate_tab(&mut self, tab: Tab) -> Tab {
        self.mode = Mode::Normal;
        self.message = None;
        self.redraw |= !self.tab.view.layout.pictures.is_empty();
        self.images.new_page();
        let old = std::mem::replace(&mut self.tab, tab);
        self.fit();
        old
    }

    fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        self.switch((self.current + if forward { 1 } else { n - 1 }) % n);
    }

    fn close_tab(&mut self) {
        if self.tabs.len() == 1 {
            self.message = Some("Poslední panel. Pavouka ukončíš klávesou q".into());
            return;
        }
        self.tabs.remove(self.current);
        self.current = self.current.min(self.tabs.len() - 1);
        if let Some(next) = self.tabs[self.current].take() {
            let mut old = self.activate_tab(next);
            old.loading = None;
            self.closed.push(old);
            if self.closed.len() > MAX_CLOSED {
                self.closed.remove(0);
            }
        }
    }

    fn reopen_tab(&mut self) {
        match self.closed.pop() {
            Some(tab) => self.add_tab(tab, false),
            None => self.message = Some("Žádný zavřený panel".into()),
        }
    }

    /// Kde na liště leží který panel: pořadí, sloupec a šířka.
    fn tab_bar(&self, width: u16) -> Vec<(usize, u16, u16)> {
        let n = self.tabs.len();
        let each = (width as usize / n).clamp(10, 26).min(width.max(1) as usize);
        let fits = (width as usize / each).max(1);
        let first = (self.current + 1).saturating_sub(fits);
        (first..n).take(fits).enumerate().map(|(i, tab)| (tab, (i * each) as u16, each as u16)).collect()
    }

    fn open_in_background(&mut self, item: usize) {
        match self.tab.view.layout.items[item].clone() {
            Item::Link(href) => match self.link_target(&href) {
                Ok(url) => self.open_tab(Request::get(url), true),
                Err(e) => self.message = Some(e),
            },
            Item::Field(_) | Item::Media { .. } => self.message = Some("Do nového panelu jde otevřít jen odkaz".into()),
        }
    }

    fn show(&mut self, page: Page, nav: Nav) {
        // Rozepsaná adresa, hledání, zkratka a nastavení zůstanou; pole a čísla patřily k předchozí stránce.
        let keep = match &self.mode {
            Mode::Prompt(p) => !matches!(p.kind, PromptKind::Field(_)),
            Mode::Settings { .. } | Mode::Prefix(_) => true,
            Mode::Normal | Mode::Hints { .. } | Mode::Select { .. } => false,
        };
        if !keep {
            self.mode = Mode::Normal;
        }
        self.redraw |= !self.tab.view.layout.pictures.is_empty();
        self.images.new_page();
        let look = self.look();
        self.tab.show(page, nav, look, &self.images);
        self.clamp();
    }

    fn history(&mut self, back: bool) {
        self.tab.loading = None;
        self.message = None;
        let (from, to) = if back { (&mut self.tab.back, &mut self.tab.forward) } else { (&mut self.tab.forward, &mut self.tab.back) };
        match from.pop() {
            Some(view) => {
                self.redraw |= !self.tab.view.layout.pictures.is_empty();
                to.push(std::mem::replace(&mut self.tab.view, view));
                self.images.new_page();
                self.fit();
            }
            None => self.message = Some(if back { "Historie je na začátku" } else { "Dál už nic není" }.into()),
        }
    }

    fn follow(&mut self, href: &str) {
        let page = &self.tab.view.page;
        let url = match self.link_target(href) {
            Ok(url) => url,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let without_fragment = |u: &Url| {
            let mut u = u.clone();
            u.set_fragment(None);
            u
        };
        if let Some(fragment) = url.fragment().filter(|_| without_fragment(&url) == without_fragment(&page.url)) {
            match self.tab.view.anchor(fragment) {
                Some(line) => self.tab.view.scroll = line,
                None if matches!(fragment, "" | "top") => self.tab.view.scroll = 0,
                None => self.message = Some(format!("Místo „{}“ na stránce není", clean(fragment))),
            }
            return self.clamp();
        }
        self.navigate(Request::get(url), Nav::Push);
    }

    /// Cíl odkazu, pokud na něj stránka smí odkazovat.
    fn link_target(&self, href: &str) -> Result<Url, String> {
        let page = &self.tab.view.page;
        let url = page.resolve(href).ok_or_else(|| format!("Neplatný odkaz: {}", clean(href)))?;
        let from = page.url.scheme();
        match url.scheme() {
            "http" | "https" => Ok(url),
            // Web nesmí odkazovat do místních souborů ani vnitřních stránek.
            "file" if matches!(from, "file" | "about") => Ok(url),
            "about" if from == "about" => Ok(url),
            "mailto" => Err("E-mailovou adresu otevřeš klávesami gx".into()),
            other => Err(format!("Odkaz typu „{other}:“ neumím otevřít")),
        }
    }

    /// Přehraje zvuk nebo video přes `mpv` a dokument ukáže v `tdf`. Když chybí, otevře výchozí aplikaci.
    fn play(&mut self, src: &str, kind: Media) {
        let url = match self.link_target(src) {
            Ok(url) => url,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let protocol = if kind == Media::Document { self.images.protocol_type() } else { self.video_protocol() };
        let youtube = kind == Media::Video && youtube::video(&url).is_some();
        let available = player::available(kind, protocol) && (!youtube || player::youtube_available());
        // Vložený dokument z webu se musí nejdřív stáhnout, stejně jako po kliknutí na odkaz.
        if kind == Media::Document && available {
            return self.navigate(Request::get(url), Nav::Push);
        }
        match player::playable(&url) {
            Ok(target) if available => {
                // V tmuxu mpv neví, kde na obrazovce leží jeho část okna.
                let windowed = kind != Media::Document && protocol == ProtocolType::Kitty && !self.images.tmux();
                let window = if windowed { Window::new(kind, self.area, self.images.font(), self.shared_memory) } else { None };
                self.playback = Some(Playback { target, kind, protocol, youtube, temporary: false, window });
            }
            Ok(target) => self.launch(&target),
            Err(e) => self.message = Some(e),
        }
    }

    /// Protokol pro video a zvuk. Ze znaků se skládají i tam, kde to tak uživatel chce.
    fn video_protocol(&self) -> ProtocolType {
        if self.text_video { ProtocolType::Halfblocks } else { self.images.protocol_type() }
    }

    /// Ukáže PDF v terminálu, nebo ho otevře ve výchozí aplikaci. `data` má jen stažený dokument.
    fn view_document(&mut self, url: &Url, data: &[u8]) {
        let protocol = self.images.protocol_type();
        let temporary = !data.is_empty();
        let local = temporary || matches!(url.scheme(), "file" | "about");
        if !local || !player::available(Media::Document, protocol) {
            return self.open_document(url);
        }
        match if temporary { player::save(url, data) } else { player::playable(url) } {
            Ok(target) => self.playback = Some(Playback { target, kind: Media::Document, protocol, youtube: false, temporary, window: None }),
            Err(e) => self.message = Some(e),
        }
    }

    /// Otevře zvuk, video nebo PDF ve výchozí aplikaci systému.
    fn open_document(&mut self, url: &Url) {
        match player::playable(url) {
            Ok(target) => self.launch(&target),
            Err(e) => self.message = Some(e),
        }
    }

    fn open_external(&mut self) {
        if let Some(Item::Media { src, .. }) = self.tab.view.focus.map(|i| self.tab.view.layout.items[i].clone()) {
            match self.link_target(&src) {
                Ok(url) => self.open_document(&url),
                Err(e) => self.message = Some(e),
            }
            return;
        }
        let page = &self.tab.view.page;
        let url = match self.tab.view.focus.map(|i| &self.tab.view.layout.items[i]) {
            Some(Item::Link(href)) => page.resolve(href),
            _ => Some(page.url.clone()),
        };
        // Místní PDF: buď odkaz, na který stránka smí vést, nebo upozornění v novém panelu.
        let allowed = |u: &Url| *u == page.url || self.link_target(u.as_str()).is_ok();
        let local = |u: &&Url| matches!(u.scheme(), "file" | "about") && net::has_pdf_extension(u) && allowed(u);
        if let Some(url) = url.as_ref().filter(local).cloned() {
            return self.open_document(&url);
        }
        let Some(url) = url.filter(|u| matches!(u.scheme(), "http" | "https" | "mailto")) else {
            self.message = Some("Tuhle adresu nejde otevřít ve výchozí aplikaci".into());
            return;
        };
        self.launch(url.as_str().as_ref());
    }

    fn launch(&mut self, target: &OsStr) {
        let child = Command::new(OPENER)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.message = Some(match child {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                format!("Otevírám ve výchozí aplikaci: {}", clean(&target.to_string_lossy()))
            }
            Err(e) => format!("{OPENER} se nepodařilo spustit: {e}"),
        });
    }

    // ---- posun a zaměření ----

    fn look(&self) -> Look {
        let w = self.area.width.saturating_sub(2);
        let width = if self.wide { w } else { w.min(TEXT_WIDTH) }.max(10) as usize;
        Look { width, reader_width: if self.wide { width } else { width.min(READER_WIDTH) }, reader: self.reader }
    }

    fn toggle_reader(&mut self) {
        self.reader = !self.reader;
        self.redraw |= !self.tab.view.layout.pictures.is_empty();
        self.fit();
        self.message = Some(match (self.reader, self.tab.view.article.is_some()) {
            (true, true) => "Režim čtení zapnutý",
            (true, false) => "Režim čtení zapnutý, na této stránce ale článek není",
            (false, _) => "Režim čtení vypnutý",
        }.into());
    }

    /// Pořadí právě platné možnosti.
    fn choice(&self, setting: Setting) -> usize {
        match setting {
            Setting::Images => self.images.show as usize,
            Setting::Wide => self.wide.into(),
            Setting::Reader => self.reader.into(),
            Setting::TextVideo => self.text_video.into(),
        }
    }

    /// Terminál bez grafiky skládá obrázky i video ze znaků vždycky.
    fn text_only(&self) -> bool {
        self.images.protocol_type() == ProtocolType::Halfblocks
    }

    /// Přepne na další, nebo předchozí možnost do ukončení programu. Trvale ji ukládá jen nabídka.
    fn step(&mut self, setting: Setting, forward: bool) {
        match setting {
            Setting::Images => {
                let count = setting.count();
                let next = |show: Show| Show::ALL[(show as usize + if forward { 1 } else { count - 1 }) % count];
                let mut show = next(self.images.show);
                // Bez grafiky by se proti zapnutým obrázkům nic nezměnilo.
                if show == Show::Text && self.text_only() {
                    show = next(show);
                }
                self.redraw |= !self.tab.view.layout.pictures.is_empty();
                self.images.show = show;
                self.images.version += 1;
                self.message = Some(format!("Obrázky {}", setting.value(show as usize)));
                self.fit();
            }
            Setting::Wide => {
                self.wide = !self.wide;
                self.fit();
            }
            Setting::Reader => self.toggle_reader(),
            Setting::TextVideo => self.text_video = !self.text_video,
        }
    }

    fn height(&self) -> usize {
        self.area.height.max(1) as usize
    }

    fn fit(&mut self) {
        let look = self.look();
        if self.tab.view.look != look || self.tab.view.images != self.images.version {
            self.tab.view.relayout(look, &self.images);
        }
        if self.images.show != Show::Nothing {
            self.images.request(&self.tab.view.layout.wanted, &self.tab.view.page.url);
        }
        self.clamp();
    }

    fn clamp(&mut self) {
        let max = self.tab.view.layout.lines.len().saturating_sub(self.height());
        self.tab.view.scroll = self.tab.view.scroll.min(max);
    }

    fn scroll(&mut self, delta: isize) {
        self.tab.view.scroll = self.tab.view.scroll.saturating_add_signed(delta);
        self.clamp();
    }

    fn reveal(&mut self, line: usize) {
        let h = self.height();
        if line < self.tab.view.scroll || line >= self.tab.view.scroll + h {
            self.tab.view.scroll = line.saturating_sub(h / 3);
            self.clamp();
        }
    }

    fn visible(&self, line: usize) -> bool {
        (self.tab.view.scroll..self.tab.view.scroll + self.height()).contains(&line)
    }

    /// Prvky na obrazovce v pořadí, v jakém dostanou čísla.
    fn visible_items(&self) -> Vec<usize> {
        let positions = &self.tab.view.layout.positions;
        (0..positions.len()).filter(|&i| positions[i].is_some_and(|(y, _)| self.visible(y))).collect()
    }

    fn move_focus(&mut self, forward: bool) {
        let positions = &self.tab.view.layout.positions;
        let current = self.tab.view.focus.filter(|&i| positions[i].is_some_and(|(y, _)| self.visible(y)));
        let shown = |i: &usize| positions[*i].is_some();
        let top = self.tab.view.scroll;
        let bottom = top + self.height();
        let next = match (current, forward) {
            (Some(i), true) => (i + 1..positions.len()).find(shown),
            (Some(i), false) => (0..i).rev().find(shown),
            (None, true) => (0..positions.len()).find(|&i| positions[i].is_some_and(|(y, _)| y >= top)),
            (None, false) => (0..positions.len()).rev().find(|&i| positions[i].is_some_and(|(y, _)| y < bottom)),
        };
        if let Some(i) = next {
            self.focus(i);
        }
    }

    /// Vybere prvek a posune stránku tak, aby byl vidět.
    fn focus(&mut self, item: usize) {
        let line = self.tab.view.layout.positions[item].map_or(0, |p| p.0);
        // Pole v rámečku má tři řádky a vidět musí být celé.
        let last = if matches!(self.tab.view.layout.items[item], Item::Field(_)) { line + 2 } else { line };
        self.tab.view.focus = Some(item);
        self.reveal(last);
        self.reveal(line);
    }

    /// Začne psát do vybraného textového pole, jinak do prvního na stránce.
    fn edit_field(&mut self) {
        let View { page, layout, focus, .. } = &self.tab.view;
        let editable = |&i: &usize| {
            layout.positions[i].is_some() && matches!(layout.items[i], Item::Field(f) if page.fields[f].kind.is_text())
        };
        match focus.filter(editable).or_else(|| (0..layout.items.len()).find(editable)) {
            Some(item) => {
                self.focus(item);
                self.activate();
            }
            None => self.message = Some("Na stránce není žádné textové pole".into()),
        }
    }

    fn find(&mut self, forward: bool, include_current: bool) {
        if self.search.is_empty() {
            return;
        }
        let lines = &self.tab.view.layout.lines;
        let n = lines.len();
        let hit = |i: &usize| !matches(&line_text(&lines[*i]), &self.search).is_empty();
        // Hledá se od horního okraje; po posunu je nalezený řádek právě tam.
        let at = self.tab.view.scroll;
        let found = if forward {
            let first = if include_current { 0 } else { 1 };
            (first..n + first).map(|d| (at + d) % n.max(1)).find(hit)
        } else {
            (1..=n).map(|d| (at + n - d) % n).find(hit)
        };
        match found {
            Some(line) => {
                let before = self.tab.view.scroll;
                self.tab.view.scroll = line;
                self.clamp();
                if before == self.tab.view.scroll && !include_current {
                    self.message = Some("Další výskyty jsou už na obrazovce".into());
                }
            }
            None => self.message = Some(format!("„{}“ na stránce není", self.search)),
        }
    }

    // ---- prvky stránky ----

    fn activate(&mut self) {
        let Some(focus) = self.tab.view.focus else { return };
        let field = match self.tab.view.layout.items[focus].clone() {
            Item::Link(href) => return self.follow(&href),
            Item::Media { src, kind } => return self.play(&src, kind),
            Item::Field(i) => i,
        };
        let f = &mut self.tab.view.page.fields[field];
        match &f.kind {
            Kind::Checkbox => f.checked = !f.checked,
            Kind::Radio => self.tab.view.page.set_radio(field),
            Kind::Submit => return self.submit(field),
            Kind::Select(options) if options.is_empty() => return,
            Kind::Select(_) => {
                self.mode = Mode::Select { field, index: f.selected };
                return;
            }
            _ => {
                let text = f.value.clone();
                return self.prompt(PromptKind::Field(field), &text);
            }
        }
        self.tab.view.relayout(self.tab.view.look, &self.images);
    }

    fn submit(&mut self, field: usize) {
        match self.tab.view.page.submit(field) {
            Ok(req) if matches!(req.url.scheme(), "http" | "https") => self.navigate(req, Nav::Push),
            Ok(req) => self.message = Some(format!("Formulář nejde odeslat na „{}:“", req.url.scheme())),
            Err(e) => self.message = Some(e),
        }
    }

    /// Načte současnou stránku znovu, tentokrát s JavaScriptem. Původní verze zůstane v historii.
    fn load_with_js(&mut self) {
        let page = &self.tab.view.page;
        if !matches!(page.url.scheme(), "http" | "https") {
            self.message = Some("Přes Firefox jde načíst jen webová stránka".into());
        } else if page.request.post.is_some() {
            self.message = Some("Výsledek odeslaného formuláře přes Firefox načíst nejde".into());
        } else {
            let nav = if page.request.js { Nav::Replace } else { Nav::Push };
            self.navigate(Request { url: page.url.clone(), post: None, js: true }, nav);
        }
    }

    fn copy_address(&mut self) {
        self.message = Some(match clipboard::copy(self.tab.view.page.url.as_str()) {
            Ok(true) => "Adresa zkopírována".into(),
            Ok(false) => "Adresa poslána do schránky přes terminál, ne každý to ale umí".into(),
            Err(e) => format!("Adresu se nepodařilo zkopírovat: {e}"),
        });
    }

    fn toggle_bookmark(&mut self) {
        let page = &self.tab.view.page;
        if page.url.scheme() == "about" {
            self.message = Some("Vnitřní stránky do záložek nepatří".into());
            return;
        }
        self.message = Some(match self.bookmarks.toggle(page.url.as_str(), &page.title) {
            Ok(true) => "Záložka přidána".into(),
            Ok(false) => "Záložka odebrána".into(),
            Err(e) => format!("Záložky se nepodařilo uložit: {e}"),
        });
    }

    // ---- události ----

    fn event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) => {
                if let Mode::Prompt(p) = &mut self.mode {
                    let multiline = matches!(p.kind, PromptKind::Field(i) if self.tab.view.page.fields[i].kind == Kind::TextArea);
                    for c in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
                        if !c.is_control() || c == '\n' && multiline {
                            p.insert(c);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn prompt(&mut self, kind: PromptKind, text: &str) {
        let text: Vec<char> = text.chars().collect();
        self.mode = Mode::Prompt(Prompt { kind, cursor: text.len(), text });
    }

    fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        match &mut self.mode {
            Mode::Normal => self.key_normal(key, ctrl),
            Mode::Prefix(first) => {
                let first = *first;
                self.key_prefix(first, key);
            }
            Mode::Prompt(_) => self.key_prompt(key, ctrl),
            Mode::Hints { .. } => self.key_hints(key),
            Mode::Settings { index } => {
                let index = *index;
                self.key_settings(key, index);
            }
            Mode::Select { field, index } => {
                let field = *field;
                let count = match &self.tab.view.page.fields[field].kind {
                    Kind::Select(options) => options.len(),
                    _ => 0,
                };
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => *index = (*index + 1).min(count.saturating_sub(1)),
                    KeyCode::Up | KeyCode::Char('k') => *index = index.saturating_sub(1),
                    KeyCode::Home => *index = 0,
                    KeyCode::End => *index = count.saturating_sub(1),
                    KeyCode::Enter => {
                        self.tab.view.page.fields[field].selected = *index;
                        self.mode = Mode::Normal;
                        self.tab.view.relayout(self.tab.view.look, &self.images);
                    }
                    KeyCode::Esc | KeyCode::Char('q') => self.mode = Mode::Normal,
                    _ => {}
                }
            }
        }
    }

    fn key_normal(&mut self, key: KeyEvent, ctrl: bool) {
        self.message = None;
        let clearing = std::mem::take(&mut self.clearing);
        let resending = std::mem::take(&mut self.resending);
        let page = self.height().saturating_sub(2).max(1) as isize;
        match key.code {
            KeyCode::Char('l') if ctrl => self.prompt(PromptKind::Address, ""),
            KeyCode::Char('f') if ctrl => self.scroll(page),
            KeyCode::Char('b') if ctrl => self.scroll(-page),
            KeyCode::Char('d') if ctrl => self.scroll(page / 2),
            KeyCode::Char('u') if ctrl => self.scroll(-page / 2),
            KeyCode::Char('t') if ctrl => self.prompt(PromptKind::NewTab, ""),
            KeyCode::Char('w') if ctrl => self.close_tab(),
            KeyCode::PageDown if ctrl => self.step_tab(true),
            KeyCode::PageUp if ctrl => self.step_tab(false),
            KeyCode::Char(c @ '1'..='9') if key.modifiers.contains(KeyModifiers::ALT) => {
                self.switch(c as usize - '1' as usize);
            }
            KeyCode::Char(_) if ctrl || key.modifiers.contains(KeyModifiers::ALT) => {}
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.scroll(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll(-1),
            KeyCode::Char('d') => self.scroll(page / 2),
            KeyCode::Char('u') => self.scroll(-page / 2),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll(page),
            KeyCode::PageUp => self.scroll(-page),
            KeyCode::Char(first @ ('g' | 'z' | 'y')) => self.mode = Mode::Prefix(first),
            KeyCode::Home => self.tab.view.scroll = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.tab.view.scroll = usize::MAX;
                self.clamp();
            }
            KeyCode::Char('m') => match self.tab.view.layout.main {
                Some(line) => {
                    self.tab.view.scroll = line;
                    self.clamp();
                }
                None => self.message = Some("Stránka nemá vyznačený hlavní obsah".into()),
            },
            KeyCode::Tab => self.move_focus(true),
            KeyCode::BackTab => self.move_focus(false),
            KeyCode::Enter => self.activate(),
            KeyCode::Char('h' | 'H') | KeyCode::Left | KeyCode::Backspace => self.history(true),
            KeyCode::Char('l' | 'L') | KeyCode::Right => self.history(false),
            KeyCode::Char('o') => self.prompt(PromptKind::Address, ""),
            KeyCode::Char(':') => self.prompt(PromptKind::Command, ""),
            KeyCode::Char('e') => {
                let url = self.tab.view.page.url.to_string();
                self.prompt(PromptKind::Address, &url);
            }
            KeyCode::Char('/') => self.prompt(PromptKind::Search, ""),
            KeyCode::Char('n') => self.find(true, false),
            KeyCode::Char('N') => self.find(false, false),
            KeyCode::Char('t' | 'O') => self.prompt(PromptKind::NewTab, ""),
            KeyCode::Char('x') => self.close_tab(),
            KeyCode::Char('X') => self.reopen_tab(),
            KeyCode::Char('.') => self.step_tab(true),
            KeyCode::Char(',') => self.step_tab(false),
            KeyCode::Char('T') => match self.tab.view.focus {
                Some(item) => self.open_in_background(item),
                None => self.message = Some("Nejdřív vyber odkaz klávesou Tab".into()),
            },
            KeyCode::Char('C') if clearing => {
                self.message = Some(match self.cookies.clear(&self.agent) {
                    Ok(()) => "Cookies smazány".into(),
                    Err(e) => format!("Cookies se nepodařilo smazat: {e}"),
                });
            }
            KeyCode::Char('C') => {
                self.clearing = true;
                self.message = Some("Smazat všechny cookies a odhlásit se ze všech webů? Potvrď znovu C".into());
            }
            KeyCode::Char('f' | 'F') if self.visible_items().is_empty() => {
                self.message = Some("Na obrazovce není žádný odkaz".into());
            }
            KeyCode::Char(c @ ('f' | 'F')) => self.mode = Mode::Hints { typed: String::new(), new_tab: c == 'F' },
            KeyCode::Char('s') => match self.tab.view.focused_field() {
                Some(field) => self.submit(field),
                None => self.message = Some("Nejdřív vyber pole formuláře klávesou Tab".into()),
            },
            KeyCode::Char('r') if self.tab.view.page.request.post.is_some() && !resending => {
                self.resending = true;
                self.message = Some("Stránka vznikla odesláním formuláře. Odeslat ho znovu? Potvrď dalším r".into());
            }
            KeyCode::Char('r') => self.navigate(self.tab.view.page.request.clone(), Nav::Replace),
            KeyCode::Char('i') => self.edit_field(),
            KeyCode::Char('J') => self.load_with_js(),
            KeyCode::Char('b') => self.toggle_bookmark(),
            KeyCode::Char('B') => self.navigate(about("bookmarks"), Nav::Push),
            KeyCode::Char('?') | KeyCode::F(1) => self.navigate(about("help"), Nav::Push),
            KeyCode::Char('S') => self.mode = Mode::Settings { index: 0 },
            KeyCode::Esc => {
                if self.tab.loading.take().is_some() {
                    self.message = Some("Načítání zrušeno".into());
                }
                self.tab.view.focus = None;
                self.search.clear();
            }
            _ => {}
        }
    }

    /// Druhá klávesa zkratky. Cokoli jiného než písmeno ji zruší.
    fn key_prefix(&mut self, first: char, key: KeyEvent) {
        self.mode = Mode::Normal;
        let KeyCode::Char(second) = key.code else { return };
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return;
        }
        match (first, second) {
            ('g', 'g') => self.tab.view.scroll = 0,
            ('g', 't') => self.step_tab(true),
            ('g', 'T') => self.step_tab(false),
            ('g', 'h') => self.navigate(about("home"), Nav::Push),
            ('g', 'x') => self.open_external(),
            ('z', 'i') => self.step(Setting::Images, true),
            ('z', 'w') => self.step(Setting::Wide, true),
            ('z', 'r') => self.step(Setting::Reader, true),
            ('y', 'y') => self.copy_address(),
            _ => self.message = Some(format!("Zkratka {first}{second} tu není")),
        }
    }

    fn key_settings(&mut self, key: KeyEvent, index: usize) {
        self.message = None;
        let last = Setting::ALL.len() - 1;
        let index = match key.code {
            KeyCode::Down | KeyCode::Char('j') => (index + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => index.saturating_sub(1),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right => {
                let setting = Setting::ALL[index];
                self.step(setting, key.code != KeyCode::Left);
                if let Err(e) = self.settings.set(setting, self.choice(setting)) {
                    self.message = Some(format!("Změna platí jen do ukončení, uložit ji nejde: {e}"));
                }
                index
            }
            KeyCode::Esc | KeyCode::Char('q' | 'S') => {
                self.mode = Mode::Normal;
                return;
            }
            _ => index,
        };
        self.mode = Mode::Settings { index };
    }

    fn key_hints(&mut self, key: KeyEvent) {
        let items = self.visible_items();
        let Mode::Hints { typed, new_tab } = &mut self.mode else { return };
        let new_tab = *new_tab;
        let mut confirm = false;
        match key.code {
            KeyCode::Char(c) if c.is_ascii_digit() => typed.push(c),
            KeyCode::Backspace if !typed.is_empty() => {
                typed.pop();
            }
            KeyCode::Enter => confirm = true,
            _ => {
                self.mode = Mode::Normal;
                return;
            }
        }
        if typed.is_empty() {
            return;
        }
        let n: usize = typed.parse().unwrap_or(0);
        if n == 0 || n > items.len() {
            self.mode = Mode::Normal;
            self.message = Some("Takové číslo tu není".into());
        } else if confirm || n * 10 > items.len() {
            self.mode = Mode::Normal;
            if new_tab {
                self.open_in_background(items[n - 1]);
            } else {
                self.tab.view.focus = Some(items[n - 1]);
                self.activate();
            }
        }
    }

    fn key_prompt(&mut self, key: KeyEvent, ctrl: bool) {
        let Mode::Prompt(p) = &mut self.mode else { return };
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Enter if alt => {
                if matches!(p.kind, PromptKind::Field(i) if self.tab.view.page.fields[i].kind == Kind::TextArea) {
                    p.insert('\n');
                }
            }
            KeyCode::Enter => {
                let (kind, text) = (p.kind, p.text.iter().collect::<String>());
                self.mode = Mode::Normal;
                self.confirm(kind, text);
            }
            KeyCode::Backspace if p.cursor > 0 => {
                p.cursor -= 1;
                p.text.remove(p.cursor);
            }
            KeyCode::Backspace if p.text.is_empty() => self.mode = Mode::Normal,
            KeyCode::Delete if p.cursor < p.text.len() => {
                p.text.remove(p.cursor);
            }
            KeyCode::Left => p.cursor = p.cursor.saturating_sub(1),
            KeyCode::Right => p.cursor = (p.cursor + 1).min(p.text.len()),
            KeyCode::Home => p.cursor = 0,
            KeyCode::End => p.cursor = p.text.len(),
            KeyCode::Char('a') if ctrl => p.cursor = 0,
            KeyCode::Char('e') if ctrl => p.cursor = p.text.len(),
            KeyCode::Char('u') if ctrl => {
                p.text.drain(..p.cursor);
                p.cursor = 0;
            }
            KeyCode::Char('w') if ctrl => {
                let mut start = p.cursor;
                while start > 0 && p.text[start - 1].is_whitespace() {
                    start -= 1;
                }
                while start > 0 && !p.text[start - 1].is_whitespace() {
                    start -= 1;
                }
                p.text.drain(start..p.cursor);
                p.cursor = start;
            }
            // Ctrl+Alt je na české klávesnici AltGr.
            KeyCode::Char(c) if !ctrl || alt => p.insert(c),
            _ => {}
        }
    }

    fn confirm(&mut self, kind: PromptKind, text: String) {
        match kind {
            PromptKind::Command if text.trim() == "q" => self.quit = true,
            PromptKind::Address | PromptKind::Command => {
                if let Some(url) = net::parse_input(&text) {
                    self.navigate(Request::get(url), Nav::Push);
                }
            }
            PromptKind::NewTab => {
                let request = net::parse_input(&text).map_or_else(|| about("home"), Request::get);
                self.open_tab(request, false);
            }
            PromptKind::Search => {
                self.search = text;
                self.find(true, true);
            }
            PromptKind::Field(i) => {
                self.tab.view.page.fields[i].value = text;
                self.tab.view.relayout(self.tab.view.look, &self.images);
                // Jediné textové pole (typicky hledání) se Enterem rovnou odešle.
                let f = &self.tab.view.page.fields[i];
                if f.kind != Kind::TextArea && f.form.is_some() && self.tab.view.page.text_inputs(i) == 1 {
                    self.submit(i);
                } else {
                    self.move_focus(true);
                }
            }
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        if let Mode::Prefix(_) = self.mode {
            // Samotný pohyb myši rozepsanou zkratku nezruší.
            if matches!(mouse.kind, MouseEventKind::Moved) {
                return;
            }
            self.mode = Mode::Normal;
        }
        if !matches!(self.mode, Mode::Normal) {
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.scroll(3),
            MouseEventKind::ScrollUp => self.scroll(-3),
            MouseEventKind::Down(MouseButton::Left) if self.tab_row.contains((mouse.column, mouse.row).into()) => {
                let column = mouse.column - self.tab_row.x;
                let bar = self.tab_bar(self.tab_row.width);
                if let Some(hit) = bar.iter().find(|(_, x, w)| (*x..x + w).contains(&column)) {
                    self.switch(hit.0);
                }
            }
            MouseEventKind::Down(button @ (MouseButton::Left | MouseButton::Middle)) => {
                let left = self.left();
                if mouse.row < self.area.y || mouse.row >= self.area.bottom() || mouse.column < left {
                    return;
                }
                let y = self.tab.view.scroll + (mouse.row - self.area.y) as usize;
                let column = (mouse.column - left) as usize;
                let hit = self.tab.view.layout.lines.get(y).and_then(|line| item_at(line, column));
                if let Some(item) = hit {
                    self.message = None;
                    if button == MouseButton::Middle {
                        return self.open_in_background(item);
                    }
                    self.tab.view.focus = Some(item);
                    self.activate();
                }
            }
            _ => {}
        }
    }

    // ---- kreslení ----

    fn left(&self) -> u16 {
        self.area.x + self.area.width.saturating_sub(self.tab.view.width as u16) / 2
    }

    fn draw(&mut self, frame: &mut Frame) {
        let full = frame.area();
        // Lišta panelů se objeví, až když je jich víc.
        // V nízkém terminálu zůstane bez rámečku, aby zbylo místo na stránku.
        let bar = match self.tabs.len() {
            1 => 0,
            _ if full.height < FRAMED_TABS => 1,
            _ => 3,
        };
        if full.height < 3 + bar || full.width < 12 {
            return;
        }
        let outline = Rect { y: full.y + bar, height: full.height - bar, ..full };
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(FRAME);
        let area = block.inner(outline);
        let tabs = Rect { height: bar, ..full };
        self.tab_row = if bar == 3 { block.inner(tabs) } else { tabs };
        if area != self.area {
            self.area = area;
            self.fit();
        }
        if bar == 3 {
            (&block).render(tabs, frame.buffer_mut());
            draw_label(frame.buffer_mut(), tabs.x + 2, tabs.y, "Panely", Style::new().add_modifier(Modifier::BOLD), TOP);
        }
        block.render(outline, frame.buffer_mut());
        self.draw_page(frame.buffer_mut());
        if bar > 0 {
            self.draw_tabs(frame.buffer_mut(), self.tab_row);
        }
        self.draw_header(frame.buffer_mut(), Rect { height: 1, ..outline });
        let bottom = Rect::new(full.x, full.bottom() - 1, full.width, 1);
        if let Some(x) = self.draw_footer(frame.buffer_mut(), bottom) {
            frame.set_cursor_position((x, bottom.y));
        }
        if bar == 3 {
            tint(frame.buffer_mut(), tabs, self.truecolor);
        }
        tint(frame.buffer_mut(), outline, self.truecolor);
        if let Mode::Select { field, index } = self.mode {
            self.draw_select(frame.buffer_mut(), field, index);
        }
        if let Mode::Settings { index } = self.mode {
            self.draw_settings(frame.buffer_mut(), index);
        }
        if let Some(Playback { kind, window: Some(window), .. }) = self.playback {
            self.draw_window(frame.buffer_mut(), window.area, kind);
        }
    }

    /// Rámeček pro video nebo zvuk. Obraz do něj kreslí `mpv`, do té doby je v něm jen upozornění.
    fn draw_window(&self, buf: &mut Buffer, inner: Rect, kind: Media) {
        let (title, text) = if kind == Media::Audio { ("Zvuk", "Načítám zvuk…") } else { ("Video", "Načítám video…") };
        let area = Rect::new(inner.x - 1, inner.y - 1, inner.width + 2, inner.height + 2);
        // Terminál se mohl těsně před přehráním zmenšit.
        if area.intersection(buf.area) != area {
            return;
        }
        self.draw_box(buf, area, title, "mezerník pauza   ← → posun   9 0 hlasitost   q zpět");
        let x = inner.x + inner.width.saturating_sub(text.width() as u16) / 2;
        buf.set_string(x, inner.y + inner.height / 2, text, Style::new().fg(Color::Yellow));
    }

    /// Prázdný rámeček přes stránku, v horní hraně s názvem a v dolní s klávesami.
    fn draw_box(&self, buf: &mut Buffer, area: Rect, title: &str, keys: &str) {
        Clear.render(area, buf);
        Block::bordered().border_type(BorderType::Rounded).border_style(FRAME).render(area, buf);
        let room = area.width.saturating_sub(6) as usize;
        draw_label(buf, area.x + 2, area.y, &shorten(title, room), Style::new().add_modifier(Modifier::BOLD), TOP);
        draw_label(buf, area.x + 2, area.bottom() - 1, &shorten(keys, room), Style::new().fg(Color::DarkGray), BOTTOM);
        tint(buf, area, self.truecolor);
    }

    fn draw_page(&mut self, buf: &mut Buffer) {
        let left = self.left();
        let right = self.area.right();
        for row in 0..self.area.height {
            let y = self.area.y + row;
            let Some(line) = self.tab.view.layout.lines.get(self.tab.view.scroll + row as usize) else { break };
            let mut x = left;
            for span in line {
                let focused = span.item.is_some() && span.item == self.tab.view.focus;
                // U pole v rámečku se zvýrazní jen vnitřek, hrany zůstanou čitelné.
                let edge = span.text.starts_with(['╭', '│', '╰']) && matches!(span.item.map(|i| &self.tab.view.layout.items[i]), Some(Item::Field(_)));
                let style = match (focused, edge) {
                    (false, _) => span.style,
                    (true, true) => span.style.add_modifier(Modifier::BOLD),
                    (true, false) => span.style.add_modifier(Modifier::REVERSED),
                };
                x = buf.set_stringn(x, y, &span.text, right.saturating_sub(x) as usize, style).0;
            }
            if !self.search.is_empty() {
                for (start, width) in matches(&line_text(line), &self.search) {
                    let start = left.saturating_add(start as u16);
                    let area = Rect::new(start, y, width as u16, 1).intersection(self.area);
                    buf.set_style(area, Style::new().bg(Color::Yellow).fg(Color::Black));
                }
            }
        }
        self.draw_pictures(buf, left);
        if let Mode::Hints { typed, .. } = &self.mode {
            let style = Style::new().bg(Color::Yellow).fg(Color::Black).add_modifier(Modifier::BOLD);
            for (n, item) in self.visible_items().into_iter().enumerate() {
                let label = (n + 1).to_string();
                if let (true, Some((line, col))) = (label.starts_with(typed.as_str()), self.tab.view.layout.positions[item]) {
                    let x = left + col as u16;
                    let y = self.area.y + (line - self.tab.view.scroll) as u16;
                    if x < right {
                        buf.set_stringn(x, y, &label, (right - x) as usize, style);
                    }
                }
            }
        }
    }

    fn draw_pictures(&mut self, buf: &mut Buffer, left: u16) {
        // Čísla odkazů ani výběr by přes obrázek nebyly vidět, tak ho na chvíli nahradí popisek.
        let show = matches!(self.mode, Mode::Normal | Mode::Prefix(_) | Mode::Prompt(_));
        let scroll = self.tab.view.scroll;
        let bottom = scroll + self.area.height as usize;
        for p in &self.tab.view.layout.pictures {
            let x = left.saturating_add(p.col as u16);
            if p.line >= bottom || p.line + p.rows <= scroll || x >= self.area.right() {
                continue;
            }
            let first = p.line.max(scroll);
            let y = self.area.y + (first - scroll) as u16;
            let shown = (p.line + p.rows).min(bottom) - first;
            if p.item.is_some() && p.item == self.tab.view.focus && x > 0 {
                for row in 0..shown as u16 {
                    buf.set_string(x - 1, y + row, "▐", Style::new().fg(Color::Yellow));
                }
            }
            let ready = if show { self.images.protocol(&p.url, (p.cols as u16, p.rows as u16)) } else { None };
            match ready {
                Some(ready) => {
                    let area = Rect::new(x, self.area.y, self.area.right() - x, self.area.height);
                    let position = SignedPosition { x: 0, y: (p.line as i64 - scroll as i64) as i16 };
                    SlicedImage::new(ready, position).render(area, buf);
                }
                None => {
                    let room = p.cols.min((self.area.right() - x) as usize);
                    let dim = Style::new().fg(Color::DarkGray);
                    buf.set_stringn(x, y, shorten("     [obrázek]", room), room, dim);
                }
            }
        }
    }

    fn draw_tabs(&self, buf: &mut Buffer, area: Rect) {
        let tabs: Vec<&Tab> = self.tabs().collect();
        for (i, x, w) in self.tab_bar(area.width) {
            let style = if i == self.current {
                Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::new().fg(Color::Gray)
            };
            let busy = if tabs[i].loading.is_some() { "… " } else { "" };
            let room = w.saturating_sub(1) as usize;
            let label = shorten(&format!(" {} {busy}{}", i + 1, tabs[i].title()), room);
            buf.set_style(Rect::new(area.x + x, area.y, room as u16, 1), style);
            buf.set_stringn(area.x + x, area.y, label, room, style);
        }
    }

    fn draw_header(&self, buf: &mut Buffer, area: Rect) {
        let page = &self.tab.view.page;
        let star = if self.bookmarks.contains(page.url.as_str()) { "★ " } else { "" };
        let js = if page.request.js { "[JS] " } else { "" };
        let reading = if self.tab.view.article.is_some() { "[Čtení] " } else { "" };
        let title = if page.title.is_empty() { "(bez názvu)" } else { &page.title };
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let title = shorten(&format!("{reading}{js}{star}{title}"), (area.width as usize * 3 / 5).saturating_sub(4));
        let x = draw_label(buf, area.x + 2, area.y, &title, bold, TOP);
        // Adresa končí dva sloupce před rohem a od názvu ji dělí aspoň kousek čáry.
        let room = area.right().saturating_sub(x + 5) as usize;
        if room >= 8 {
            let url = shorten(page.url.as_str(), room);
            draw_label(buf, area.right() - url.width() as u16 - 4, area.y, &url, Style::default(), TOP);
        }
    }

    /// Vrací sloupec kurzoru, pokud se právě píše.
    fn draw_footer(&self, buf: &mut Buffer, area: Rect) -> Option<u16> {
        let width = area.width as usize;
        if let Mode::Prompt(p) = &self.mode {
            let label = match p.kind {
                PromptKind::Address | PromptKind::Command => "Adresa nebo hledání: ".to_string(),
                PromptKind::NewTab => "Nový panel – adresa nebo hledání: ".to_string(),
                PromptKind::Search => "/".to_string(),
                PromptKind::Field(i) => {
                    let f = &self.tab.view.page.fields[i];
                    let name = if f.label.is_empty() { clean(&f.name) } else { f.label.clone() };
                    let hint = if f.kind == Kind::TextArea { " (Alt+Enter = nový řádek)" } else { "" };
                    format!("{}{hint}: ", shorten(&name, width / 4))
                }
            };
            let secret = matches!(p.kind, PromptKind::Field(i) if self.tab.view.page.fields[i].kind == Kind::Password);
            let show = |c: char| if secret { '•' } else if c == '\n' { '⏎' } else { c };
            let bold = Style::new().add_modifier(Modifier::BOLD);
            let end = area.right() - 3;
            buf.set_string(area.x + 2, area.y, BOTTOM.0, FRAME);
            buf.set_string(area.x + 3, area.y, " ".repeat((end - area.x - 3) as usize), Style::new().fg(Color::Reset));
            buf.set_string(end, area.y, BOTTOM.1, FRAME);
            let (x, _) = buf.set_stringn(area.x + 3, area.y, &label, width / 2, bold);
            let room = end.saturating_sub(x + 1) as usize;
            // Dlouhý text se posune tak, aby byl kurzor vidět.
            let mut start = p.cursor;
            let mut used = 0;
            while start > 0 {
                let w = show(p.text[start - 1]).width().unwrap_or(0);
                if used + w > room {
                    break;
                }
                used += w;
                start -= 1;
            }
            let text: String = p.text[start..].iter().map(|&c| show(c)).collect();
            buf.set_stringn(x, area.y, text, room, Style::default());
            return Some(x + used as u16);
        }

        let lines = self.tab.view.layout.lines.len();
        let max = lines.saturating_sub(self.height());
        let percent = (self.tab.view.scroll * 100).checked_div(max);
        let position = percent.map_or_else(|| "vše".to_string(), |p| format!("{p} %"));
        let start = area.right() - position.width() as u16 - 4;
        let dim = Style::new().fg(Color::DarkGray);
        draw_label(buf, start, area.y, &position, dim, BOTTOM);

        let (text, style) = if let Mode::Hints { typed, new_tab } = &self.mode {
            let to = if *new_tab { " do nového panelu" } else { "" };
            (format!("Číslo odkazu{to}: {typed}"), Style::new().add_modifier(Modifier::BOLD))
        } else if let Mode::Prefix(first) = self.mode {
            let keys = match first {
                'g' => "g začátek   t T panely   h domů   x výchozí aplikace",
                'z' => "i obrázky   w šířka   r čtení",
                _ => "y zkopírovat adresu stránky",
            };
            (format!("{first}:  {keys}"), Style::new().add_modifier(Modifier::BOLD))
        } else if let Some(l) = &self.tab.loading {
            let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            let tick = l.since.elapsed().as_millis() as usize / 80 % frames.len();
            (format!("{} Načítám{} {}  (Esc zruší)", frames[tick], if l.request.js { " přes Firefox" } else { "" }, l.request.url), Style::new().fg(Color::Yellow))
        } else if let Some(m) = &self.message {
            (m.clone(), Style::new().fg(Color::Yellow))
        } else {
            match self.tab.view.focus.map(|i| &self.tab.view.layout.items[i]) {
                Some(Item::Link(href)) => {
                    let url = self.tab.view.page.resolve(href).map_or_else(|| clean(href), |u| u.to_string());
                    (url, Style::new().fg(Color::Blue))
                }
                Some(Item::Media { kind: Media::Document, .. }) => ("Enter otevře, gx použije výchozí aplikaci".into(), Style::new().fg(Color::Cyan)),
                Some(Item::Media { .. }) => ("Enter přehraje, gx použije výchozí aplikaci".into(), Style::new().fg(Color::Cyan)),
                Some(Item::Field(_)) => ("Enter upraví nebo stiskne, s odešle formulář".into(), dim),
                None => (": adresa   f odkazy   / hledat   h zpět   ? nápověda   q konec".into(), dim),
            }
        };
        let room = start.saturating_sub(area.x + 5) as usize;
        if room > 0 {
            draw_label(buf, area.x + 2, area.y, &shorten(&text, room), style, BOTTOM);
        }
        None
    }

    fn draw_select(&self, buf: &mut Buffer, field: usize, index: usize) {
        let Kind::Select(options) = &self.tab.view.page.fields[field].kind else { return };
        let widest = options.iter().map(|o| o.1.width()).max().unwrap_or(0);
        let w = (widest as u16).saturating_add(4).max(12).min(self.area.width);
        let h = (options.len().min(1000) as u16 + 2).min(self.area.height);
        let area = Rect::new(self.area.x + (self.area.width - w) / 2, self.area.y + (self.area.height - h) / 2, w, h);
        Clear.render(area, buf);
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(FRAME);
        let inner = block.inner(area);
        block.render(area, buf);
        tint(buf, area, self.truecolor);
        let first = (index + 1).saturating_sub(inner.height as usize);
        for (row, (i, (_, label))) in options.iter().enumerate().skip(first).take(inner.height as usize).enumerate() {
            let line = Rect::new(inner.x, inner.y + row as u16, inner.width, 1);
            let style = if i == index { Style::new().add_modifier(Modifier::REVERSED) } else { Style::default() };
            buf.set_style(line, style);
            buf.set_stringn(line.x + 1, line.y, label, line.width.saturating_sub(1) as usize, style);
        }
    }

    fn draw_settings(&self, buf: &mut Buffer, index: usize) {
        let count = Setting::ALL.len() as u16;
        // Pod seznamem je prázdný řádek a vysvětlivka k vybranému nastavení.
        let (w, h) = (62.min(self.area.width), (count + 4).min(self.area.height));
        let area = Rect::new(self.area.x + (self.area.width - w) / 2, self.area.y + (self.area.height - h) / 2, w, h);
        self.draw_box(buf, area, "Nastavení", "↑ ↓ výběr   Enter přepne   Esc zavře");
        let inner = area.inner(Margin::new(1, 1));
        let room = inner.width.saturating_sub(2) as usize;
        let dim = Style::new().fg(Color::DarkGray);
        let explained = inner.height >= count + 2;
        let rows = if explained { count } else { inner.height };
        let first = (index + 1).saturating_sub(rows as usize);
        let widest = Setting::ALL.iter().map(|s| s.label().width()).max().unwrap_or(0);
        for (row, (i, setting)) in Setting::ALL.into_iter().enumerate().skip(first).take(rows as usize).enumerate() {
            let line = Rect::new(inner.x, inner.y + row as u16, inner.width, 1);
            let label = setting.label();
            let text = format!("{label}{}   {}", " ".repeat(widest - label.width()), setting.value(self.choice(setting)));
            let end = buf.set_stringn(line.x + 1, line.y, shorten(&text, room), room, Style::default()).0;
            let shortcut = setting.shortcut().map(|c| format!("klávesy {c}")).unwrap_or_default();
            let x = line.right().saturating_sub(shortcut.width() as u16 + 1);
            if x > end {
                buf.set_string(x, line.y, shortcut, dim);
            }
            if i == index {
                buf.set_style(line, Style::new().fg(Color::Reset).add_modifier(Modifier::REVERSED));
            }
        }
        if explained {
            let output = player::video_output(self.video_protocol());
            let hint = match Setting::ALL[index] {
                Setting::Images => match self.images.show {
                    Show::Best if self.text_only() => "Tento terminál je umí jen ze znaků.",
                    Show::Best => "Když se nezobrazují správně, přepni je na znaky.",
                    Show::Text => "Hrubší obraz, ale funguje v každém terminálu.",
                    Show::Nothing => "Na stránce zůstanou jen jejich popisky.",
                }
                .into(),
                Setting::Wide => "Kratší řádky se lépe čtou, delší využijí široký terminál.".into(),
                Setting::Reader => "Z článku nechá jen text bez okolí stránky.".into(),
                Setting::TextVideo if self.text_only() => {
                    format!("mpv {output}. Tento terminál nic lepšího neumí.")
                }
                Setting::TextVideo if self.text_video => format!("mpv {output}. Hrubší obraz, ale funguje všude."),
                Setting::TextVideo => format!("mpv {output}. Když video nejde, přepni na znaky."),
            };
            buf.set_stringn(inner.x + 1, inner.bottom() - 1, shorten(&hint, room), room, dim);
        }
    }
}

impl Prompt {
    fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += 1;
    }
}

/// Zakončení popisku vsazeného do horní a dolní hrany rámečku.
const TOP: (&str, &str) = ("┐", "┌");
const BOTTOM: (&str, &str) = ("┘", "└");

/// Vsadí popisek do hrany rámečku. Vrací sloupec za ním.
fn draw_label(buf: &mut Buffer, x: u16, y: u16, text: &str, style: Style, ends: (&str, &str)) -> u16 {
    let x = buf.set_stringn(x, y, ends.0, 1, FRAME).0;
    // Bez vlastní barvy by popisek převzal barvu hrany pod sebou.
    let style = Style::new().fg(Color::Reset).patch(style);
    let x = buf.set_stringn(x, y, text, usize::MAX, style).0;
    buf.set_stringn(x, y, ends.1, 1, FRAME).0
}

/// Obarví hrany rámečku přechodem přes celou obrazovku, takže sousední rámečky na sebe navazují.
/// Popisky a značky v hraně mají vlastní barvu a nemění se.
fn tint(buf: &mut Buffer, frame: Rect, truecolor: bool) {
    let screen = buf.area;
    for position in frame.positions() {
        let edge = position.x == frame.x
            || position.x + 1 == frame.right()
            || position.y == frame.y
            || position.y + 1 == frame.bottom();
        if edge && Some(buf[position].fg) == FRAME.fg {
            let part = |at: u16, size: u16| f32::from(at) / f32::from(size.max(2) - 1);
            let t = (part(position.x - screen.x, screen.width) + part(position.y - screen.y, screen.height)) / 2.0;
            buf[position].fg = purple(t, truecolor);
        }
    }
}

/// Barva přechodu v místě `t` od 0 do 1.
fn purple(t: f32, truecolor: bool) -> Color {
    let last = PURPLE.len() - 1;
    let t = t.clamp(0.0, 1.0) * last as f32;
    if !truecolor {
        return Color::Indexed(PURPLE_256[t.round() as usize]);
    }
    let i = (t as usize).min(last - 1);
    let (from, to) = (PURPLE[i], PURPLE[i + 1]);
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * (t - i as f32)).round() as u8;
    Color::Rgb(mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
}

fn item_at(line: &Line, column: usize) -> Option<usize> {
    let mut x = 0;
    for span in line {
        x += span.text.width();
        if column < x {
            return span.item;
        }
    }
    None
}

/// Výskyty hledaného textu jako (sloupec, šířka), bez ohledu na velikost písmen.
fn matches(text: &str, needle: &str) -> Vec<(usize, usize)> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let needle: Vec<char> = needle.chars().map(lower).collect();
    let chars: Vec<char> = text.chars().collect();
    let width = |cs: &[char]| cs.iter().map(|c| c.width().unwrap_or(0)).sum::<usize>();
    let mut found = Vec::new();
    let mut i = 0;
    while !needle.is_empty() && i + needle.len() <= chars.len() {
        if chars[i..i + needle.len()].iter().map(|&c| lower(c)).eq(needle.iter().copied()) {
            found.push((width(&chars[..i]), width(&chars[i..i + needle.len()])));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    found
}

fn shorten(s: &str, room: usize) -> String {
    if s.width() <= room {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in s.chars() {
        used += c.width().unwrap_or(0);
        if used > room {
            break;
        }
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    out
}

/// Záložky v textovém souboru: na každém řádku adresa, tabulátor a název.
struct Bookmarks {
    path: Option<PathBuf>,
    list: Vec<(String, String)>,
}

impl Bookmarks {
    /// Načte záložky z disku. Druhá hodnota je případné varování pro uživatele.
    fn load(path: Option<PathBuf>) -> (Self, Option<String>) {
        let (list, warning) = match path.as_deref().map_or_else(|| Ok(Vec::new()), Self::read) {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(format!("Záložky nejdou načíst: {e}"))),
        };
        (Self { path, list }, warning)
    }

    fn read(path: &Path) -> io::Result<Vec<(String, String)>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                return Err(io::Error::other("bookmarks.tsv není platný text v UTF-8"));
            }
            Err(e) => return Err(e),
        };
        let lines = text.lines().filter(|l| !l.trim().is_empty());
        let split = lines.map(|l| l.split_once('\t').unwrap_or((l, "")));
        Ok(split.map(|(u, t)| (u.to_string(), t.to_string())).collect())
    }

    fn contains(&self, url: &str) -> bool {
        self.list.iter().any(|(u, _)| u == url)
    }

    /// Přidá, nebo odebere záložku. Mění čerstvě načtený soubor, takže změny jiných spuštěných Pavouků zachová.
    fn toggle(&mut self, url: &str, title: &str) -> io::Result<bool> {
        let path = self.path.as_ref().ok_or_else(|| io::Error::other("neznámý domovský adresář"))?;
        // Rozhoduje to, co uživatel vidí v záhlaví.
        let add = !self.contains(url);
        let _lock = cookies::lock(path)?;
        // Vadný soubor se nepřepisuje, ať se dá zachránit.
        let mut list = Self::read(path)?;
        list.retain(|(u, _)| u != url);
        if add {
            list.push((url.to_string(), title.to_string()));
        }
        let text: String = list.iter().map(|(u, t)| format!("{u}\t{t}\n")).collect();
        cookies::replace(path, text.as_bytes())?;
        self.list = list;
        Ok(add)
    }

    fn html(&self) -> String {
        if self.list.is_empty() {
            return "<p>Zatím žádné. Stránku přidáš klávesou <b>b</b>.</p>".into();
        }
        let items: String = self
            .list
            .iter()
            .map(|(u, t)| format!("<li><a href=\"{}\">{}</a></li>", escape(u), escape(if t.is_empty() { u } else { t })))
            .collect();
        format!("<ul>{items}</ul>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_matches_in_columns() {
        assert_eq!(matches("Kůň a KŮŇ", "kůň"), [(0, 3), (6, 3)]);
        assert_eq!(matches("日本 a", "A"), [(5, 1)]);
        assert!(matches("abc", "").is_empty());
    }

    #[test]
    fn license_covers_libraries() {
        let html = license();
        assert!(html.contains("https://github.com/") && html.contains("END OF TERMS AND CONDITIONS"));
        // Přímé závislosti z Cargo.toml.
        let manifest = include_str!("../Cargo.toml");
        let section = manifest.split("[dependencies]").nth(1).unwrap().split("\n[").next().unwrap();
        for name in section.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).map(|l| l.0) {
            assert!(html.contains(&format!(">{name}</a>")), "chybí {name}");
        }
        assert!(html.contains("Mozilla Public License Version 2.0") && html.contains("The Rust Project Contributors"));
    }

    #[test]
    fn home_shows_version_on_the_right() {
        let page = internal_page(about("home").url, &Bookmarks { path: None, list: Vec::new() }).unwrap();
        let version = concat!("v", env!("CARGO_PKG_VERSION"));
        let layout = render(&page, 60, None, true, None);
        let line = layout.lines.iter().find(|l| line_text(l).starts_with("Pavouk")).unwrap();
        assert_eq!(line_text(line), format!("Pavouk{version:>54}"));
        assert!(line.last().unwrap().style.add_modifier.contains(ratatui::style::Modifier::ITALIC));

        // V úzkém okně se verze přesune pod nadpis.
        let layout = render(&page, 10, None, true, None);
        let lines: Vec<_> = layout.lines.iter().map(|l| line_text(l).trim().to_string()).collect();
        assert!(lines.windows(2).any(|w| w == ["Pavouk", version]), "{lines:?}");
    }

    #[test]
    fn readme_is_self_contained() {
        let page = internal_page(about("readme").url, &Bookmarks { path: None, list: Vec::new() }).unwrap();
        let layout = render(&page, 100, None, true, None);
        let text: Vec<_> = layout.lines.iter().map(line_text).collect();
        assert!(text.iter().any(|l| l.starts_with("├─") && l.contains('┼')), "tabulky se nepřevedly");
        // Odkaz na soubor v repozitáři by v programu nikam nevedl, `readme` ho musí nahradit.
        for item in &layout.items {
            let Item::Link(href) = item else { panic!("nečekaný prvek {item:?}") };
            let known = href.strip_prefix("about:").is_some_and(|name| static_page(name).is_some());
            assert!(href.starts_with("https://") || known, "{href}");
        }
        let html = readme();
        assert!(html.contains("about:napis") && !html.contains("assets/"));
        assert!(html.contains("<h2>Funkce</h2>") && !html.contains("<h2>Ukázky</h2>"));
    }

    #[test]
    fn style_page_offers_existing_samples() {
        // Ukázková stránka odkazuje jen na ukázky, které opravdu existují.
        let page = internal_page(about("style").url, &Bookmarks { path: None, list: Vec::new() }).unwrap();
        let items = render(&page, 80, None, true, None).items;
        let samples: Vec<_> = items.iter().filter_map(|i| if let Item::Media { src, .. } = i { Some(src) } else { None }).collect();
        let (internal, web): (Vec<_>, Vec<_>) = samples.into_iter().partition(|s| s.starts_with("about:"));
        assert_eq!(internal.len(), 3);
        assert!(internal.iter().all(|s| player::sample(s.strip_prefix("about:").unwrap()).is_some()));
        assert_eq!(web, ["https://www.youtube.com/watch?v=Vq2Ndje2YJo"]);
    }

    #[test]
    fn bookmarks_survive_other_instances_and_damage() {
        let dir = std::env::temp_dir().join(format!("pavouk-test-bookmarks-{}", std::process::id()));
        let path = dir.join("bookmarks.tsv");
        let load = || Bookmarks::load(Some(path.clone()));
        let saved = || std::fs::read_to_string(&path).unwrap();

        let ((mut a, warning), (mut b, _)) = (load(), load());
        assert_eq!(warning, None);
        assert!(a.toggle("https://a.cz/", "A").unwrap());
        assert!(b.toggle("https://b.cz/", "B").unwrap());
        assert_eq!(saved(), "https://a.cz/\tA\nhttps://b.cz/\tB\n");
        assert!(!a.toggle("https://a.cz/", "A").unwrap());
        assert_eq!(saved(), "https://b.cz/\tB\n");
        assert!(a.contains("https://b.cz/"));

        let damaged = b"https://b.cz/\tB\nhttps://c.cz/\t\xe1\n";
        std::fs::write(&path, damaged).unwrap();
        let (mut c, warning) = load();
        assert!(warning.is_some());
        assert!(c.toggle("https://d.cz/", "D").is_err() && a.toggle("https://d.cz/", "D").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), damaged);
        // Po opravě souboru jde ukládat i bez nového spuštění.
        std::fs::write(&path, "https://b.cz/\tB\n").unwrap();
        assert!(c.toggle("https://d.cz/", "D").unwrap());
        assert_eq!(saved(), "https://b.cz/\tB\nhttps://d.cz/\tD\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn frame_fades_through_logo_colors() {
        let steps = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let shades = PURPLE.map(|(r, g, b)| Color::Rgb(r, g, b));
        assert_eq!(steps.map(|t| purple(t, true)), shades);
        assert_eq!(steps.map(|t| purple(t, false)), PURPLE_256.map(Color::Indexed));

        let area = Rect::new(0, 0, 10, 4);
        let mut buf = Buffer::empty(area);
        Block::bordered().border_style(FRAME).render(area, &mut buf);
        draw_label(&mut buf, 2, 0, "x", Style::new().fg(Color::Blue), TOP);
        draw_label(&mut buf, 5, 0, "x", Style::new(), TOP);
        tint(&mut buf, area, true);
        assert_eq!(buf[(0, 0)].fg, shades[0]);
        assert_eq!(buf[(9, 3)].fg, shades[3]);
        assert_eq!(buf[(3, 0)].fg, Color::Blue);
        assert_eq!(buf[(6, 0)].fg, Color::Reset);
        assert!(buf.content.iter().all(|c| Some(c.fg) != FRAME.fg));
    }

    #[test]
    fn shortens_to_width() {
        assert_eq!(shorten("abcdef", 4), "abc…");
        assert_eq!(shorten("abc", 3), "abc");
        assert_eq!(shorten("abc", 0), "");
    }
}
