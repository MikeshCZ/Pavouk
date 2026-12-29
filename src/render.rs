//! Převod DOM na řádky textu o dané šířce.

use std::collections::HashMap;

use ego_tree::{NodeId, NodeRef};
use ratatui::style::{Color, Modifier, Style};
use scraper::Node;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use url::Url;

use crate::images::{Known, Sizes, too_small};
use crate::page::{Kind, Page, attr, clean, tag};

/// Šířka pro měření přirozené velikosti buněk tabulky.
const UNBOUNDED: usize = 10_000;
/// Hlouběji zanořené prvky se vypíší jako prostý text, aby nepřetekl zásobník.
const MAX_DEPTH: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Link(String),
    Field(usize),
}

#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub item: Option<usize>,
}

pub type Line = Vec<Span>;

/// Místo vyhrazené pro obrázek.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub url: Url,
    pub line: usize,
    pub col: usize,
    pub cols: usize,
    pub rows: usize,
    pub item: Option<usize>,
}

pub struct Layout {
    pub lines: Vec<Line>,
    pub pictures: Vec<Picture>,
    /// Obrázky, které by se zobrazily, kdyby byly stažené.
    pub wanted: Vec<Url>,
    pub items: Vec<Item>,
    /// Řádek a sloupec, kde prvek začíná. `None`, pokud nemá viditelný text.
    pub positions: Vec<Option<(usize, usize)>>,
    pub anchors: HashMap<String, usize>,
    /// Řádek, kde začíná hlavní obsah.
    pub main: Option<usize>,
}

pub fn line_text(line: &Line) -> String {
    line.iter().map(|s| s.text.as_str()).collect()
}

fn line_width(line: &Line) -> usize {
    line.iter().map(|s| s.text.width()).sum()
}

/// Bez `images` se místo obrázků vypíšou popisky.
pub fn render(page: &Page, width: usize, images: Option<&Sizes>) -> Layout {
    let mut r = Renderer {
        fields: page.fields.iter().enumerate().map(|(i, f)| (f.node, i)).collect(),
        page,
        images,
        wanted: Vec::new(),
        out: Out::new(width.max(10)),
        items: Vec::new(),
        lists: Vec::new(),
    };
    r.walk(page.html.tree.root(), Ctx::default());
    r.out.flush();
    let Out { lines, anchors, pictures, .. } = r.out;
    let mut wanted = r.wanted;
    let mut seen = std::collections::HashSet::new();
    wanted.retain(|u| seen.insert(u.clone()));

    let mut positions = vec![None; r.items.len()];
    for (y, line) in lines.iter().enumerate() {
        let mut x = 0;
        for span in line {
            if let Some(i) = span.item {
                positions[i].get_or_insert((y, x));
            }
            x += span.text.width();
        }
    }
    let mut map = HashMap::new();
    let mut main = None;
    for (name, line) in anchors {
        let line = line.min(lines.len().saturating_sub(1));
        if name == MAIN {
            main.get_or_insert(line);
        } else {
            map.entry(name).or_insert(line);
        }
    }
    Layout { lines, pictures, wanted, items: r.items, positions, anchors: map, main }
}

/// Vnitřní název kotvy hlavního obsahu; skutečné id nemůže obsahovat řídicí znak.
const MAIN: &str = "\0main";

struct Prefix {
    /// Odrážka pro první řádek, má stejnou šířku jako `rest`.
    first: Option<String>,
    rest: String,
}

/// Skládá slova do řádků a hlídá odsazení a prázdné řádky.
struct Out {
    width: usize,
    lines: Vec<Line>,
    cur: Line,
    cur_w: usize,
    word: Line,
    word_w: usize,
    space: Option<(Style, Option<usize>)>,
    prefixes: Vec<Prefix>,
    /// Hloubka odsazení, se kterou se má před dalším řádkem vložit mezera.
    blank: Option<usize>,
    anchors: Vec<(String, usize)>,
    pictures: Vec<Picture>,
    /// Počet dosud vypsaných znaků.
    emitted: usize,
}

fn push_str(line: &mut Line, text: &str, style: Style, item: Option<usize>) {
    match line.last_mut() {
        Some(s) if s.style == style && s.item == item => s.text.push_str(text),
        _ => line.push(Span { text: text.to_string(), style, item }),
    }
}

impl Out {
    fn new(width: usize) -> Self {
        Self {
            width,
            lines: Vec::new(),
            cur: Vec::new(),
            cur_w: 0,
            word: Vec::new(),
            word_w: 0,
            space: None,
            prefixes: Vec::new(),
            blank: None,
            anchors: Vec::new(),
            pictures: Vec::new(),
            emitted: 0,
        }
    }

    fn avail(&self) -> usize {
        let used: usize = self.prefixes.iter().map(|p| p.rest.width()).sum();
        self.width.saturating_sub(used).max(1)
    }

    fn put_char(&mut self, c: char, style: Style, item: Option<usize>) {
        // Řídicí znaky, měkké dělení a přepínače směru textu se nevypisují.
        if c.is_control() || matches!(c, '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') {
            return;
        }
        let c = if c == '\u{a0}' { ' ' } else { c };
        push_str(&mut self.word, c.encode_utf8(&mut [0; 4]), style, item);
        self.word_w += c.width().unwrap_or(0);
        self.emitted += 1;
    }

    fn text(&mut self, text: &str, ctx: Ctx) {
        for c in text.chars() {
            match c {
                '\n' if ctx.pre => self.newline(),
                '\t' if ctx.pre => (0..4).for_each(|_| self.put_char(' ', ctx.style, ctx.item)),
                ' ' | '\t' | '\n' | '\r' | '\x0c' if !ctx.pre => {
                    self.flush_word();
                    self.space.get_or_insert((ctx.style, ctx.item));
                }
                _ => self.put_char(c, ctx.style, ctx.item),
            }
        }
    }

    /// Text, ve kterém se mezery zachovají a neláme se v nich.
    fn literal(&mut self, text: &str, ctx: Ctx) {
        text.chars().for_each(|c| self.put_char(c, ctx.style, ctx.item));
    }

    fn flush_word(&mut self) {
        if self.word.is_empty() {
            return;
        }
        let avail = self.avail();
        let word = std::mem::take(&mut self.word);
        let word_w = std::mem::take(&mut self.word_w);
        let space = self.space.take().filter(|_| !self.cur.is_empty());
        if !self.cur.is_empty() && self.cur_w + space.is_some() as usize + word_w > avail {
            self.commit();
        } else if let Some((style, item)) = space {
            // Mezera patří k odkazu, jen když jím pokračuje i následující slovo.
            let inside = item.is_some() && word[0].item == item && self.cur.last().is_some_and(|s| s.item == item);
            let (style, item) = if inside { (style, item) } else { (Style::default(), None) };
            push_str(&mut self.cur, " ", style, item);
            self.cur_w += 1;
        }
        if word_w <= avail {
            for s in word {
                push_str(&mut self.cur, &s.text, s.style, s.item);
            }
            self.cur_w += word_w;
            return;
        }
        for s in word {
            for c in s.text.chars() {
                let w = c.width().unwrap_or(0);
                if self.cur_w + w > avail && !self.cur.is_empty() {
                    self.commit();
                }
                push_str(&mut self.cur, c.encode_utf8(&mut [0; 4]), s.style, s.item);
                self.cur_w += w;
            }
        }
    }

    fn commit(&mut self) {
        let content = std::mem::take(&mut self.cur);
        self.cur_w = 0;
        self.push_line(content);
    }

    fn push_line(&mut self, content: Line) {
        if let Some(depth) = self.blank.take() {
            self.push_blank(depth);
        }
        let mut line = Line::new();
        let dim = Style::new().fg(Color::DarkGray);
        for p in &mut self.prefixes {
            let text = p.first.take().unwrap_or_else(|| p.rest.clone());
            push_str(&mut line, &text, dim, None);
        }
        line.extend(content);
        self.lines.push(line);
    }

    fn push_blank(&mut self, depth: usize) {
        let blank = |l: &Line| l.iter().all(|s| s.item.is_none() && s.text.chars().all(|c| c == ' ' || c == '│'));
        let after_picture = self.pictures.last().is_some_and(|p| p.line + p.rows == self.lines.len());
        if !after_picture && self.lines.last().is_none_or(blank) {
            return;
        }
        let text: String = self.prefixes.iter().take(depth).map(|p| p.rest.as_str()).collect();
        let text = text.trim_end().to_string();
        self.lines.push(vec![Span { text, style: Style::new().fg(Color::DarkGray), item: None }]);
    }

    /// Vyhradí místo pro obrázek. Mezery nesou odkaz, takže na obrázek jde kliknout.
    fn picture(&mut self, url: Url, cols: usize, rows: usize, item: Option<usize>) {
        self.flush();
        for row in 0..rows {
            self.push_line(vec![Span { text: " ".repeat(cols), style: Style::default(), item }]);
            if row == 0 {
                let line = self.lines.len() - 1;
                let col = self.width - self.avail().min(self.width);
                self.pictures.push(Picture { url: url.clone(), line, col, cols, rows, item });
            }
        }
        self.emitted += 1;
    }

    /// Ukončí rozepsaný řádek, pokud na něm něco je.
    fn flush(&mut self) {
        self.flush_word();
        self.space = None;
        if !self.cur.is_empty() {
            self.commit();
        }
    }

    /// Vynucený konec řádku, i prázdného.
    fn newline(&mut self) {
        self.flush_word();
        self.space = None;
        self.commit();
    }

    fn margin(&mut self) {
        self.flush();
        let depth = self.prefixes.len();
        self.blank = Some(self.blank.map_or(depth, |b| b.min(depth)));
    }

    fn push_prefix(&mut self, first: Option<String>, rest: &str) {
        self.flush();
        let deep = self.avail() < rest.width() + 20;
        let rest = if deep { String::new() } else { rest.to_string() };
        let first = first.filter(|_| !deep);
        self.prefixes.push(Prefix { first, rest });
    }

    fn pop_prefix(&mut self) {
        self.flush();
        self.prefixes.pop();
        self.blank = self.blank.map(|b| b.min(self.prefixes.len()));
    }

    fn anchor(&mut self, name: &str) {
        let pending = self.cur.is_empty() && self.blank.is_some() && !self.lines.is_empty();
        self.anchors.push((name.to_string(), self.lines.len() + pending as usize));
    }
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    style: Style,
    item: Option<usize>,
    pre: bool,
    depth: usize,
}

struct Renderer<'a> {
    page: &'a Page,
    images: Option<&'a Sizes<'a>>,
    wanted: Vec<Url>,
    fields: HashMap<NodeId, usize>,
    out: Out,
    items: Vec<Item>,
    /// Zásobník seznamů; `Some` je pořadové číslo číslovaného seznamu.
    lists: Vec<Option<i64>>,
}

struct Cell<'a> {
    node: NodeRef<'a, Node>,
    col: usize,
    span: usize,
}

impl<'a> Renderer<'a> {
    fn children(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        for child in node.children() {
            self.walk(child, ctx);
        }
    }

    fn item(&mut self, item: Item) -> Option<usize> {
        self.items.push(item);
        Some(self.items.len() - 1)
    }

    fn walk(&mut self, node: NodeRef<'a, Node>, mut ctx: Ctx) {
        if let Some(text) = node.value().as_text() {
            return self.out.text(text, ctx);
        }
        let Some(el) = node.value().as_element() else {
            return self.children(node, ctx);
        };
        let name = el.name();
        let hidden_css = el.attr("style").is_some_and(|s| {
            let s = s.to_ascii_lowercase().replace(' ', "");
            s.contains("display:none") || s.contains("visibility:hidden")
        });
        if hidden_css
            || el.attr("hidden").is_some()
            || matches!(name, "script" | "style" | "template" | "svg" | "math" | "head" | "canvas" | "datalist" | "object")
        {
            // <meta refresh> bývá v hlavičce a bez JavaScriptu je často jediná cesta dál.
            if name == "head" {
                self.meta_refresh(node, ctx);
            }
            return;
        }
        ctx.depth += 1;
        if ctx.depth > MAX_DEPTH {
            for n in node.descendants() {
                let visible = !n.parent().is_some_and(|p| matches!(tag(p), "script" | "style"));
                if let Some(t) = n.value().as_text().filter(|_| visible) {
                    self.out.text(t, ctx);
                }
            }
            return;
        }
        if let Some(id) = el.attr("id") {
            self.out.anchor(id);
        }
        if matches!(name, "main" | "article") || el.attr("role") == Some("main") {
            self.out.flush();
            self.out.anchor(MAIN);
        }

        let bold = ctx.style.add_modifier(Modifier::BOLD);
        match name {
            "b" | "strong" => self.children(node, Ctx { style: bold, ..ctx }),
            "i" | "em" | "cite" | "dfn" | "var" => {
                self.children(node, Ctx { style: ctx.style.add_modifier(Modifier::ITALIC), ..ctx })
            }
            "u" | "ins" => self.children(node, Ctx { style: ctx.style.add_modifier(Modifier::UNDERLINED), ..ctx }),
            "s" | "del" | "strike" => {
                self.children(node, Ctx { style: ctx.style.add_modifier(Modifier::CROSSED_OUT), ..ctx })
            }
            "mark" => self.children(node, Ctx { style: ctx.style.fg(Color::Yellow), ..ctx }),
            "code" | "kbd" | "samp" | "tt" if !ctx.pre => {
                self.children(node, Ctx { style: ctx.style.fg(Color::Green), ..ctx })
            }
            "br" => self.out.newline(),
            "a" => self.link(node, ctx),
            "img" => self.image(node, ctx),
            "iframe" | "video" | "audio" | "embed" => self.media(node, ctx),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let style = match name {
                    "h1" => bold.fg(Color::Magenta).add_modifier(Modifier::UNDERLINED),
                    "h2" => bold.fg(Color::Magenta),
                    "h3" => bold.fg(Color::Yellow),
                    _ => bold,
                };
                self.block(node, Ctx { style, ..ctx });
            }
            "p" | "figure" | "form" | "fieldset" => self.block(node, ctx),
            "pre" => self.block(node, Ctx { style: ctx.style.fg(Color::Green), pre: true, ..ctx }),
            "blockquote" => {
                self.out.margin();
                self.out.push_prefix(None, "│ ");
                self.children(node, ctx);
                self.out.pop_prefix();
                self.out.margin();
            }
            "ul" | "ol" | "menu" => {
                let start = el.attr("start").and_then(|s| s.parse().ok()).unwrap_or(1);
                let nested = !self.lists.is_empty();
                if nested { self.out.flush() } else { self.out.margin() }
                self.lists.push((name == "ol").then_some(start));
                self.children(node, ctx);
                self.lists.pop();
                if nested { self.out.flush() } else { self.out.margin() }
            }
            "li" => {
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n = n.saturating_add(1);
                        format!("{:>2}. ", *n - 1)
                    }
                    _ => "• ".to_string(),
                };
                let rest = " ".repeat(marker.width());
                self.out.push_prefix(Some(marker), &rest);
                self.children(node, ctx);
                self.out.pop_prefix();
            }
            "dt" => {
                self.out.flush();
                self.children(node, Ctx { style: bold, ..ctx });
                self.out.flush();
            }
            "dd" => {
                self.out.push_prefix(None, "   ");
                self.children(node, ctx);
                self.out.pop_prefix();
            }
            "hr" => {
                self.out.flush();
                let w = if self.out.width >= UNBOUNDED { 3 } else { self.out.avail() };
                self.out.push_line(vec![Span { text: "─".repeat(w), style: Style::new().fg(Color::DarkGray), item: None }]);
            }
            "table" => self.table(node, ctx),
            "input" | "button" | "select" | "textarea" => self.field(node, ctx),
            "address" | "article" | "aside" | "body" | "caption" | "center" | "details" | "dialog" | "div" | "dl"
            | "figcaption" | "footer" | "header" | "hgroup" | "html" | "legend" | "main" | "nav" | "section"
            | "summary" | "tr" | "tbody" | "thead" | "tfoot" => {
                self.out.flush();
                self.children(node, ctx);
                self.out.flush();
            }
            _ => self.children(node, ctx),
        }
    }

    fn block(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        self.out.margin();
        self.children(node, ctx);
        self.out.margin();
    }

    fn link(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        if let Some(name) = attr(node, "name") {
            self.out.anchor(name);
        }
        let Some(href) = attr(node, "href") else {
            return self.children(node, ctx);
        };
        if href.trim_start().to_ascii_lowercase().starts_with("javascript:") {
            return self.children(node, ctx);
        }
        let item = self.item(Item::Link(href.to_string()));
        let ctx = Ctx { item, style: ctx.style.fg(Color::Blue).add_modifier(Modifier::UNDERLINED), ..ctx };
        let before = self.out.emitted;
        self.children(node, ctx);
        if self.out.emitted == before {
            // Odkaz jen s ikonou: zkusíme popisek pro čtečky.
            if let Some(label) = attr(node, "aria-label").or(attr(node, "title")).filter(|l| !l.trim().is_empty()) {
                self.out.text(&format!("[{}]", label.trim()), ctx);
            }
        }
    }

    fn image(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        let alt = attr(node, "alt").unwrap_or("").trim();
        let src = image_source(node);
        // Odkaz vzniká vždy, aby se číslování prvků po dotažení obrázků nezměnilo.
        let ctx = self.media_ctx(src, ctx);
        if self.picture(node, src, ctx) || alt.is_empty() {
            return;
        }
        self.out.text(&format!("[{alt}]"), ctx);
    }

    /// Vloží obrázek, pokud už je stažený. Jinak ho případně zařadí ke stažení.
    fn picture(&mut self, node: NodeRef<'a, Node>, src: Option<&str>, ctx: Ctx) -> bool {
        let (Some(images), Some(src)) = (self.images, src) else { return false };
        let pixels = |name| attr(node, name).and_then(|v| v.trim().trim_end_matches("px").parse::<u32>().ok());
        let declared = pixels("width").filter(|w| *w > 0);
        if too_small(declared, pixels("height").filter(|h| *h > 0)) || self.out.avail() < 6 {
            return false;
        }
        let Some(url) = self.page.resolve(src) else { return false };
        // Weby s odloženým načítáním mívají tentýž obrázek ještě jednou v <noscript>.
        let repeated = self.out.pictures.last().is_some_and(|p| p.url == url) || self.wanted.last() == Some(&url);
        if repeated && node.ancestors().any(|n| tag(n) == "x-noscript") {
            return true;
        }
        match (images.lookup)(&url) {
            Known::Unknown => self.wanted.push(url),
            Known::Missing => {}
            Known::Ready(w, h) => {
                let (cols, rows) = images.fit((w, h), declared, self.out.avail());
                self.out.picture(url, cols, rows, ctx.item);
                return true;
            }
        }
        false
    }

    fn media(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        let src = attr(node, "src")
            .or_else(|| node.descendants().find(|n| tag(*n) == "source").and_then(|n| attr(n, "src")))
            .filter(|s| !s.is_empty() && !s.starts_with("about:"));
        if let Some(src) = src {
            let title = attr(node, "title").map(|t| format!(": {t}")).unwrap_or_default();
            self.out.flush();
            self.labelled_link(&format!("[{}{title}]", tag(node)), Some(src), ctx);
            self.out.flush();
        }
    }

    /// Popisek obrázku či videa. Uvnitř odkazu zůstává jeho součástí, jinak vede na zdroj.
    fn labelled_link(&mut self, label: &str, src: Option<&str>, ctx: Ctx) {
        let ctx = self.media_ctx(src, ctx);
        self.out.text(label, ctx);
    }

    fn media_ctx(&mut self, src: Option<&str>, ctx: Ctx) -> Ctx {
        let mut ctx = Ctx { pre: false, ..ctx };
        if ctx.item.is_none() {
            ctx.style = ctx.style.fg(Color::Cyan);
            if let Some(src) = src.filter(|s| !s.starts_with("data:") && !s.starts_with("about:")) {
                ctx.item = self.item(Item::Link(src.to_string()));
            }
        }
        ctx
    }

    fn meta_refresh(&mut self, head: NodeRef<'a, Node>, ctx: Ctx) {
        for n in head.descendants().filter(|n| tag(*n) == "meta") {
            if !attr(n, "http-equiv").is_some_and(|h| h.eq_ignore_ascii_case("refresh")) {
                continue;
            }
            let content = attr(n, "content").unwrap_or("");
            if let Some(at) = content.to_ascii_lowercase().find("url=") {
                let url = content[at + 4..].trim().trim_matches(['"', '\'']);
                self.labelled_link(&format!("Stránka přesměrovává na: {url}"), Some(url), ctx);
                self.out.margin();
            }
        }
    }

    fn field(&mut self, node: NodeRef<'a, Node>, ctx: Ctx) {
        let dim = Ctx { style: Style::new().fg(Color::DarkGray), item: None, ..ctx };
        let Some(&idx) = self.fields.get(&node.id()) else {
            // Tlačítka ovládaná JavaScriptem a nahrávání souborů nic nedělají.
            match attr(node, "type") {
                Some("file") => self.out.literal("[soubor – nepodporováno]", dim),
                _ if tag(node) == "button" => self.children(node, dim),
                _ => {}
            }
            return;
        };
        let page = self.page;
        let f = &page.fields[idx];
        if f.kind == Kind::Hidden {
            return;
        }
        let max = self.out.avail().saturating_sub(2).max(3);
        let fit = |s: &str, w: usize| {
            let mut out = String::new();
            let mut used = 0;
            for c in s.chars() {
                let cw = c.width().unwrap_or(0);
                if used + cw > w {
                    break;
                }
                out.push(c);
                used += cw;
            }
            (out, used)
        };
        let text = match &f.kind {
            Kind::Checkbox => if f.checked { "[x]" } else { "[ ]" }.to_string(),
            Kind::Radio => if f.checked { "(•)" } else { "( )" }.to_string(),
            Kind::Submit => format!("[ {} ]", fit(&f.label, max.saturating_sub(2)).0),
            Kind::Select(options) => {
                let label = options.get(f.selected).map_or("", |o| o.1.as_str());
                format!("[{} ▾]", fit(label, max.saturating_sub(2)).0)
            }
            _ => {
                let size = if f.kind == Kind::TextArea { 50 } else { f.size }.min(max);
                let shown = match f.kind {
                    Kind::Password => "•".repeat(f.value.chars().count()),
                    _ if f.value.is_empty() => f.label.clone(),
                    _ => f.value.replace('\n', "⏎"),
                };
                let (text, used) = fit(&clean(&shown), size);
                format!("[{text}{}]", "_".repeat(size - used))
            }
        };
        if f.disabled {
            return self.out.literal(&text, dim);
        }
        let color = if f.kind == Kind::Submit { Color::Yellow } else { Color::Cyan };
        let item = self.item(Item::Field(idx));
        self.out.literal(&text, Ctx { style: Style::new().fg(color), item, ..ctx });
    }

    /// Vykreslí buňku samostatně do dané šířky.
    fn cell(&mut self, node: NodeRef<'a, Node>, width: usize, ctx: Ctx) -> Out {
        let outer = std::mem::replace(&mut self.out, Out::new(width));
        let lists = std::mem::take(&mut self.lists);
        let bold = ctx.style.add_modifier(Modifier::BOLD);
        let style = if tag(node) == "th" { bold } else { ctx.style };
        if let Some(id) = attr(node, "id") {
            self.out.anchor(id);
        }
        self.children(node, Ctx { style, ..ctx });
        self.out.flush();
        self.lists = lists;
        std::mem::replace(&mut self.out, outer)
    }

    fn table(&mut self, table: NodeRef<'a, Node>, ctx: Ctx) {
        self.out.margin();
        let mut row_nodes = Vec::new();
        for n in table.children() {
            match tag(n) {
                "tr" => row_nodes.push(n),
                "thead" | "tbody" | "tfoot" => row_nodes.extend(n.children().filter(|r| tag(*r) == "tr")),
                "caption" => self.walk(n, ctx),
                _ => {}
            }
        }
        let (rows, cols) = grid(&row_nodes);
        let nested = table.descendants().skip(1).any(|n| tag(n) == "table");
        let header = rows.first().is_some_and(|r| !r.is_empty() && r.iter().all(|c| tag(c.node) == "th"));
        let gap = if header { 3 } else { 2 };
        let room = self.out.avail().saturating_sub(gap * cols.saturating_sub(1));

        // Tabulky použité k rozvržení stránky a příliš těsné tabulky vypíšeme pod sebe.
        if nested || cols < 2 || room < cols * 5 {
            for (tr, row) in row_nodes.iter().zip(&rows) {
                if let Some(id) = attr(*tr, "id") {
                    self.out.anchor(id);
                }
                for c in row {
                    let style = if tag(c.node) == "th" { ctx.style.add_modifier(Modifier::BOLD) } else { ctx.style };
                    self.out.flush();
                    self.children(c.node, Ctx { style, ..ctx });
                    self.out.flush();
                }
            }
            return self.out.margin();
        }

        let mut natural = vec![0; cols];
        for c in rows.iter().flatten().filter(|c| c.span == 1) {
            let items = self.items.len();
            let measured = self.cell(c.node, UNBOUNDED, ctx);
            self.items.truncate(items);
            let w = measured.lines.iter().map(line_width).max().unwrap_or(0);
            natural[c.col] = natural[c.col].max(w);
        }
        let widths = distribute(&natural, room);

        for (y, (tr, row)) in row_nodes.iter().zip(&rows).enumerate() {
            if let Some(id) = attr(*tr, "id") {
                self.out.anchor(id);
            }
            let mut rendered = Vec::new();
            for c in row {
                let w = widths[c.col..c.col + c.span].iter().sum::<usize>() + gap * (c.span - 1);
                rendered.push((c.col, w, self.cell(c.node, w.max(1), ctx)));
            }
            let base = self.out.lines.len() + (self.out.blank.is_some() && !self.out.lines.is_empty()) as usize;
            for (_, _, cell) in &mut rendered {
                self.out.anchors.extend(cell.anchors.drain(..).map(|(n, l)| (n, l + base)));
            }
            let indent = self.out.width - self.out.avail().min(self.out.width);
            for (col, _, cell) in &mut rendered {
                let left = indent + widths[..*col].iter().sum::<usize>() + gap * *col;
                let moved = cell.pictures.drain(..).map(|p| Picture { line: p.line + base, col: p.col + left, ..p });
                self.out.pictures.extend(moved);
            }
            let height = rendered.iter().map(|(_, _, c)| c.lines.len()).max().unwrap_or(0);
            let dim = Style::new().fg(Color::DarkGray);
            for i in 0..height {
                let mut line = Line::new();
                let mut x = 0;
                for (col, w, cell) in &rendered {
                    let start = widths[..*col].iter().sum::<usize>() + gap * col;
                    let padding = start.saturating_sub(x);
                    if header && *col > 0 && padding >= gap {
                        push_str(&mut line, &" ".repeat(padding - 2), Style::default(), None);
                        push_str(&mut line, "│ ", dim, None);
                    } else {
                        push_str(&mut line, &" ".repeat(padding), Style::default(), None);
                    }
                    x = x.max(start);
                    if let Some(content) = cell.lines.get(i) {
                        x += line_width(content).min(*w);
                        line.extend(content.iter().cloned());
                    }
                }
                self.out.push_line(line);
            }
            if header && y == 0 {
                let rule = widths.iter().map(|w| "─".repeat(*w)).collect::<Vec<_>>().join("─┼─");
                self.out.push_line(vec![Span { text: rule, style: dim, item: None }]);
            }
        }
        self.out.margin();
    }
}

/// Adresa obrázku, včetně běžných způsobů odloženého načítání.
fn image_source<'a>(node: NodeRef<'a, Node>) -> Option<&'a str> {
    let lazy = ["data-src", "data-lazy-src", "data-original"].into_iter().find_map(|name| attr(node, name));
    let first_of = |set: &'a str| set.split_whitespace().next().map(|s| s.trim_end_matches(','));
    lazy.into_iter()
        .chain(attr(node, "src"))
        .chain(attr(node, "srcset").or(attr(node, "data-srcset")).and_then(first_of))
        .find(|s| !s.trim().is_empty() && !s.starts_with("data:"))
}

/// Rozmístí buňky do sloupců s ohledem na colspan a rowspan.
fn grid<'a>(rows: &[NodeRef<'a, Node>]) -> (Vec<Vec<Cell<'a>>>, usize) {
    let mut occupied: Vec<usize> = Vec::new();
    let mut cols = 0;
    let mut out = Vec::new();
    for tr in rows {
        let mut col = 0;
        let mut row = Vec::new();
        let mut next = vec![0; occupied.len()];
        for (i, left) in occupied.iter().enumerate() {
            next[i] = left.saturating_sub(1);
        }
        for node in tr.children().filter(|n| matches!(tag(*n), "td" | "th")) {
            let number = |name, max| attr(node, name).and_then(|s| s.trim().parse().ok()).unwrap_or(1usize).clamp(1, max);
            let (span, down) = (number("colspan", 50), number("rowspan", 1000));
            while occupied.get(col).is_some_and(|left| *left > 0) {
                col += 1;
            }
            if next.len() < col + span {
                next.resize(col + span, 0);
            }
            next[col..col + span].iter_mut().for_each(|n| *n = (*n).max(down - 1));
            row.push(Cell { node, col, span });
            col += span;
            cols = cols.max(col);
        }
        occupied = next;
        out.push(row);
    }
    (out, cols)
}

/// Úzké sloupce dostanou, co potřebují, zbytek se rozdělí mezi široké.
fn distribute(natural: &[usize], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&i| natural[i]);
    let mut widths = vec![0; natural.len()];
    let mut left = room;
    for (done, &i) in order.iter().enumerate() {
        widths[i] = natural[i].min(left / (natural.len() - done));
        left -= widths[i];
    }
    widths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::tests::page;

    fn text(html: &str, width: usize) -> Vec<String> {
        render(&page(html), width, None).lines.iter().map(|l| line_text(l).trim_end().to_string()).collect()
    }

    #[test]
    fn wraps_and_collapses() {
        assert_eq!(text("<p>jedna  dva\n tři <b>čty</b>ři</p><p>pět</p>", 14), ["jedna dva tři", "čtyři", "", "pět"]);
        assert_eq!(text("abcdefghijklmno", 10), ["abcdefghij", "klmno"]);
        assert_eq!(text("a<br><br>b", 10), ["a", "", "b"]);
    }

    #[test]
    fn lists_and_quotes() {
        let html = "<p>x</p><ol start=9><li>a<li>b<ul><li>c</ul></ol><blockquote><p>q</p><p>r</p></blockquote>y";
        assert_eq!(
            text(html, 40),
            ["x", "", " 9. a", "10. b", "    • c", "", "│ q", "│", "│ r", "", "y"]
        );
    }

    #[test]
    fn pre_keeps_layout() {
        assert_eq!(text("<pre>\na  b\n\n  <b>c</b></pre>", 40), ["a  b", "", "  c"]);
    }

    #[test]
    fn data_table() {
        let html = "<table><tr><th>A<th>B<tr><td rowspan=2>1<td>dva<tr><td>x</table>";
        assert_eq!(text(html, 40), ["A │ B", "──┼────", "1 │ dva", "  │ x"]);
    }

    #[test]
    fn table_fits_width_and_items_are_unique() {
        let long = "slovo ".repeat(40);
        let html = format!("<table><tr><td><a href=1>a</a><td>{long}<td><a href=2>{long}</a></table>");
        let l = render(&page(&html), 60, None);
        assert!(l.lines.iter().all(|l| line_width(l) <= 60));
        assert_eq!(l.items, [Item::Link("1".into()), Item::Link("2".into())]);
        assert!(l.positions.iter().all(Option::is_some));
    }

    #[test]
    fn hidden_and_unsafe_content() {
        assert_eq!(text("<script>x</script><p hidden>x<p style='display: none'>x<p>a\u{1b}[31m\u{202e}b", 40), ["a[31mb"]);
        assert_eq!(text("<noscript><p>bez js</p></noscript>", 40), ["bez js"]);
        assert_eq!(text("<a href='javascript:x()'>k</a>", 40), ["k"]);
    }

    #[test]
    fn links_and_anchors() {
        let l = render(&page("<p>úvod</p><h2 id=k>K</h2><p><a href=/x>dlouhý odkaz</a> <a href=/i aria-label=Ikona></a>"), 40, None);
        assert_eq!(l.anchors["k"], 2);
        assert_eq!(l.positions, [Some((4, 0)), Some((4, 13))]);
        assert_eq!(line_text(&l.lines[4]), "dlouhý odkaz [Ikona]");
    }

    #[test]
    fn pictures_reserve_space() {
        let lookup = |u: &Url| if u.path() == "/a.png" { Known::Ready(200, 60) } else { Known::Unknown };
        let sizes = Sizes { font: (10, 20), lookup: &lookup };
        let html = "<p>x</p><blockquote><a href=/z><img src=/a.png></a></blockquote>y
            <img src=/b.png alt=B><img src=/i.png width=16 alt=ikona><noscript><img src=/b.png alt=B></noscript>
            <table><tr><td>abc<td><img src=/a.png width=100></table>";
        let l = render(&page(html), 60, Some(&sizes));
        let at: Vec<_> = l.pictures.iter().map(|p| (p.line, p.col, p.cols, p.rows)).collect();
        assert_eq!(at, [(2, 2, 20, 3), (8, 5, 10, 2)]);
        assert_eq!(line_text(&l.lines[6]), "y [B][ikona]");
        assert_eq!(l.wanted, [Url::parse("https://example.com/b.png").unwrap()]);
        assert_eq!(l.items[l.pictures[0].item.unwrap()], Item::Link("/z".into()));
        // Číslování prvků nezávisí na tom, jestli jsou obrázky stažené.
        assert_eq!(l.items, render(&page(html), 60, None).items);
    }

    #[test]
    fn internal_picture_is_not_a_link() {
        let sizes = Sizes { font: (10, 20), lookup: &|_| Known::Ready(100, 40) };
        let l = render(&page("<img src='about:logo' alt=''><h1>x</h1>"), 60, Some(&sizes));
        assert!(l.items.is_empty());
        let text: Vec<_> = l.lines.iter().map(|l| line_text(l).trim_end().to_string()).collect();
        assert_eq!(text, ["", "", "", "x"]);
    }

    #[test]
    fn lazy_sources() {
        let p = page("<img src='data:image/gif;base64,x' data-src=/a><img srcset='/b 1x, /c 2x'><img src='data:x'>");
        let found: Vec<_> =
            p.html.tree.root().descendants().filter(|n| tag(*n) == "img").map(image_source).collect();
        assert_eq!(found, [Some("/a"), Some("/b"), None]);
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let html = format!("{}konec", "<div><i>".repeat(2_000));
        assert_eq!(text(&html, 40), ["konec"]);
    }
}
