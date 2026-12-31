//! Zobrazená stránka: rozvržení, posun, výběr prvku a hledání.

use ratatui_image::picker::ProtocolType;
use unicode_width::UnicodeWidthChar;
use url::Url;

use super::App;
use crate::images::{Show, Sizes, Store};
use crate::page::Page;
use crate::reader::{self, Article};
use crate::render::{Item, Layout, line_text, render};
use crate::settings::Setting;

const TEXT_WIDTH: u16 = 100;
/// V režimu čtení jsou řádky kratší, lépe se sledují očima.
const READER_WIDTH: usize = 76;

/// Jak se mají stránky zobrazovat.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Look {
    pub(super) width: usize,
    pub(super) reader_width: usize,
    pub(super) reader: bool,
}

pub(super) struct View {
    pub(super) page: Page,
    pub(super) layout: Layout,
    pub(super) look: Look,
    /// Článek nalezený v režimu čtení. Bez něj se zobrazuje celá stránka.
    pub(super) article: Option<Article>,
    pub(super) width: usize,
    /// Verze úložiště obrázků, se kterou rozvržení vzniklo.
    images: u64,
    pub(super) scroll: usize,
    pub(super) focus: Option<usize>,
}

impl View {
    pub(super) fn new(page: Page, look: Look, images: &Store) -> Self {
        let article = find_article(&page, look);
        let width = if article.is_some() { look.reader_width } else { look.width };
        let layout = lay_out(&page, width, images, article.as_ref());
        Self { page, layout, look, article, width, images: images.version, scroll: 0, focus: None }
    }

    /// Rozvrhne stránku znovu, protože se změnil její obsah.
    pub(super) fn refresh(&mut self, images: &Store) {
        self.relayout(self.look, images);
    }

    pub(super) fn relayout(&mut self, look: Look, images: &Store) {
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

    pub(super) fn anchor(&self, fragment: &str) -> Option<usize> {
        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        self.layout.anchors.get(fragment).or_else(|| self.layout.anchors.get(&*decoded)).copied()
    }

    pub(super) fn focused_field(&self) -> Option<usize> {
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

impl App {
    pub(super) fn look(&self) -> Look {
        let w = self.area.width.saturating_sub(2);
        let width = if self.wide { w } else { w.min(TEXT_WIDTH) }.max(10) as usize;
        Look { width, reader_width: if self.wide { width } else { width.min(READER_WIDTH) }, reader: self.reader }
    }

    fn toggle_reader(&mut self) {
        self.reader = !self.reader;
        self.redraw |= !self.tabs.view().layout.pictures.is_empty();
        self.fit();
        self.message = Some(match (self.reader, self.tabs.view().article.is_some()) {
            (true, true) => "Režim čtení zapnutý",
            (true, false) => "Režim čtení zapnutý, na této stránce ale článek není",
            (false, _) => "Režim čtení vypnutý",
        }.into());
    }

    /// Pořadí právě platné možnosti.
    pub(super) fn choice(&self, setting: Setting) -> usize {
        match setting {
            Setting::Images => self.images.show as usize,
            Setting::Wide => self.wide.into(),
            Setting::Reader => self.reader.into(),
            Setting::TextVideo => self.text_video.into(),
        }
    }

    /// Terminál bez grafiky skládá obrázky i video ze znaků vždycky.
    pub(super) fn text_only(&self) -> bool {
        self.images.protocol_type() == ProtocolType::Halfblocks
    }

    /// Přepne na další, nebo předchozí možnost do ukončení programu. Trvale ji ukládá jen nabídka.
    pub(super) fn step(&mut self, setting: Setting, forward: bool) {
        match setting {
            Setting::Images => {
                let count = setting.count();
                let next = |show: Show| Show::ALL[(show as usize + if forward { 1 } else { count - 1 }) % count];
                let mut show = next(self.images.show);
                // Bez grafiky by se proti zapnutým obrázkům nic nezměnilo.
                if show == Show::Text && self.text_only() {
                    show = next(show);
                }
                self.redraw |= !self.tabs.view().layout.pictures.is_empty();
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

    pub(super) fn height(&self) -> usize {
        self.area.height.max(1) as usize
    }

    pub(super) fn fit(&mut self) {
        let look = self.look();
        if self.tabs.view().look != look || self.tabs.view().images != self.images.version {
            self.tabs.view_mut().relayout(look, &self.images);
        }
        if self.images.show != Show::Nothing {
            self.images.request(&self.tabs.view().layout.wanted, &self.tabs.view().page.url);
        }
        self.clamp();
    }

    pub(super) fn clamp(&mut self) {
        let max = self.tabs.view().layout.lines.len().saturating_sub(self.height());
        self.tabs.view_mut().scroll = self.tabs.view().scroll.min(max);
    }

    pub(super) fn scroll(&mut self, delta: isize) {
        self.tabs.view_mut().scroll = self.tabs.view().scroll.saturating_add_signed(delta);
        self.clamp();
    }

    fn reveal(&mut self, line: usize) {
        let h = self.height();
        if line < self.tabs.view().scroll || line >= self.tabs.view().scroll + h {
            self.tabs.view_mut().scroll = line.saturating_sub(h / 3);
            self.clamp();
        }
    }

    fn visible(&self, line: usize) -> bool {
        (self.tabs.view().scroll..self.tabs.view().scroll + self.height()).contains(&line)
    }

    /// Prvky na obrazovce v pořadí, v jakém dostanou čísla.
    pub(super) fn visible_items(&self) -> Vec<usize> {
        let positions = &self.tabs.view().layout.positions;
        (0..positions.len()).filter(|&i| positions[i].is_some_and(|(y, _)| self.visible(y))).collect()
    }

    pub(super) fn move_focus(&mut self, forward: bool) {
        let positions = &self.tabs.view().layout.positions;
        let current = self.tabs.view().focus.filter(|&i| positions[i].is_some_and(|(y, _)| self.visible(y)));
        let shown = |i: &usize| positions[*i].is_some();
        let top = self.tabs.view().scroll;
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
    pub(super) fn focus(&mut self, item: usize) {
        let line = self.tabs.view().layout.positions[item].map_or(0, |p| p.0);
        // Pole v rámečku má tři řádky a vidět musí být celé.
        let last = if matches!(self.tabs.view().layout.items[item], Item::Field(_)) { line + 2 } else { line };
        self.tabs.view_mut().focus = Some(item);
        self.reveal(last);
        self.reveal(line);
    }

    pub(super) fn find(&mut self, forward: bool, include_current: bool) {
        if self.search.is_empty() {
            return;
        }
        let lines = &self.tabs.view().layout.lines;
        let n = lines.len();
        let hit = |i: &usize| !matches(&line_text(&lines[*i]), &self.search).is_empty();
        // Hledá se od horního okraje; po posunu je nalezený řádek právě tam.
        let at = self.tabs.view().scroll;
        let found = if forward {
            let first = if include_current { 0 } else { 1 };
            (first..n + first).map(|d| (at + d) % n.max(1)).find(hit)
        } else {
            (1..=n).map(|d| (at + n - d) % n).find(hit)
        };
        match found {
            Some(line) => {
                let before = self.tabs.view().scroll;
                self.tabs.view_mut().scroll = line;
                self.clamp();
                if before == self.tabs.view().scroll && !include_current {
                    self.message = Some("Další výskyty jsou už na obrazovce".into());
                }
            }
            None => self.message = Some(format!("„{}“ na stránce není", self.search)),
        }
    }
}

/// Výskyty hledaného textu jako (sloupec, šířka), bez ohledu na velikost písmen.
pub(super) fn matches(text: &str, needle: &str) -> Vec<(usize, usize)> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_matches_in_columns() {
        assert_eq!(matches("Kůň a KŮŇ", "kůň"), [(0, 3), (6, 3)]);
        assert_eq!(matches("日本 a", "A"), [(5, 1)]);
        assert!(matches("abc", "").is_empty());
    }
}
