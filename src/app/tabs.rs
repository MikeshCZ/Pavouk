//! Panely a jejich historie.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::App;
use super::input::{Mode, PromptKind};
use super::view::{Look, View};
use crate::images::Store;
use crate::net::{self, Request};
use crate::page::Page;
use crate::pages::{about, internal_page};
use crate::render::Item;

const MAX_HISTORY: usize = 30;
const MAX_CLOSED: usize = 10;

/// Co se má stát se současnou stránkou, až dorazí nová.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Nav {
    Push,
    Replace,
}

pub(super) struct Loading {
    pub(super) id: u64,
    pub(super) request: Request,
    pub(super) nav: Nav,
    pub(super) since: Instant,
    pub(super) cancel: Arc<AtomicBool>,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) struct Tab {
    pub(super) view: View,
    back: Vec<View>,
    forward: Vec<View>,
    pub(super) loading: Option<Loading>,
}

impl Tab {
    pub(super) fn new(view: View) -> Self {
        Self { view, back: Vec::new(), forward: Vec::new(), loading: None }
    }

    pub(super) fn show(&mut self, page: Page, nav: Nav, look: Look, images: &Store) {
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

    pub(super) fn title(&self) -> &str {
        match &self.loading {
            Some(l) => l.request.url.host_str().unwrap_or("Načítám"),
            None if self.view.page.title.is_empty() => self.view.page.url.as_str(),
            None => &self.view.page.title,
        }
    }
}

impl App {
    pub(super) fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().map(|t| t.as_ref().unwrap_or(&self.tab))
    }

    pub(super) fn open_tab(&mut self, request: Request, background: bool) {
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

    pub(super) fn switch(&mut self, to: usize) {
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

    pub(super) fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        self.switch((self.current + if forward { 1 } else { n - 1 }) % n);
    }

    pub(super) fn close_tab(&mut self) {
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

    pub(super) fn reopen_tab(&mut self) {
        match self.closed.pop() {
            Some(tab) => self.add_tab(tab, false),
            None => self.message = Some("Žádný zavřený panel".into()),
        }
    }

    /// Kde na liště leží který panel: pořadí, sloupec a šířka.
    pub(super) fn tab_bar(&self, width: u16) -> Vec<(usize, u16, u16)> {
        let n = self.tabs.len();
        let each = (width as usize / n).clamp(10, 26).min(width.max(1) as usize);
        let fits = (width as usize / each).max(1);
        let first = (self.current + 1).saturating_sub(fits);
        (first..n).take(fits).enumerate().map(|(i, tab)| (tab, (i * each) as u16, each as u16)).collect()
    }

    pub(super) fn open_in_background(&mut self, item: usize) {
        match self.tab.view.layout.items[item].clone() {
            Item::Link(href) => match self.link_target(&href) {
                Ok(url) => self.open_tab(Request::get(url), true),
                Err(e) => self.message = Some(e),
            },
            Item::Field(_) | Item::Media { .. } => self.message = Some("Do nového panelu jde otevřít jen odkaz".into()),
        }
    }

    pub(super) fn show(&mut self, page: Page, nav: Nav) {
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

    pub(super) fn history(&mut self, back: bool) {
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
}
