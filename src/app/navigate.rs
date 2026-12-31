//! Načítání stránek, odkazy a formuláře.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use url::Url;

use super::App;
use super::input::{Mode, PromptKind};
use super::tabs::{Loading, Nav};
use super::view::View;
use crate::clipboard;
use crate::js;
use crate::net::{self, Request, Response};
use crate::page::{Kind, Page, clean};
use crate::pages::{error_page, internal_page};
use crate::player;
use crate::render::{Item, Media};

impl App {
    pub(super) fn navigate(&mut self, request: Request, nav: Nav) {
        self.message = None;
        if request.url.scheme() == "about" {
            self.tabs.current_mut().loading = None;
            if net::has_pdf_extension(&request.url) {
                return self.view_document(&request.url, &[]);
            }
            match internal_page(request.url, &self.bookmarks) {
                Some(page) => self.show(page, nav),
                None => self.message = Some("Taková vnitřní stránka není".into()),
            }
            return;
        }
        let loading = self.start(request, nav, false);
        self.tabs.current_mut().loading = Some(loading);
    }

    /// Spustí načítání na pozadí. Zahozením výsledku se zruší.
    pub(super) fn start(&mut self, request: Request, nav: Nav, background: bool) -> Loading {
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

    pub(super) fn loaded(&mut self, id: u64, result: Result<Response, String>) {
        // Odpovědi zrušených požadavků se zahodí.
        let Some(loading) = self.tabs.current_mut().loading.take_if(|l| l.id == id) else {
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
                if document.is_none() || self.tabs.view().page.url.as_str() == "about:blank" {
                    self.show(Page::new(loading.request.clone(), res), loading.nav);
                }
                if let Some((url, data)) = document {
                    self.view_document(&url, &data);
                } else if status >= 400 {
                    self.message = Some(format!("Server odpověděl chybou {status}"));
                }
            }
            Err(e) if self.tabs.view().page.url.as_str() == "about:blank" => {
                self.show(error_page(loading.request.clone(), &e), Nav::Replace);
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn loaded_in_background(&mut self, id: u64, result: Result<Response, String>) {
        let look = self.look();
        let Some(tab) = self.tabs.waiting_for(id) else { return };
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

    fn follow(&mut self, href: &str) {
        let page = &self.tabs.view().page;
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
            match self.tabs.view().anchor(fragment) {
                Some(line) => self.tabs.view_mut().scroll = line,
                None if matches!(fragment, "" | "top") => self.tabs.view_mut().scroll = 0,
                None => self.message = Some(format!("Místo „{}“ na stránce není", clean(fragment))),
            }
            return self.clamp();
        }
        self.navigate(Request::get(url), Nav::Push);
    }

    /// Cíl odkazu, pokud na něj stránka smí odkazovat.
    pub(super) fn link_target(&self, href: &str) -> Result<Url, String> {
        let page = &self.tabs.view().page;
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

    /// Začne psát do vybraného textového pole, jinak do prvního na stránce.
    pub(super) fn edit_field(&mut self) {
        let View { page, layout, focus, .. } = self.tabs.view();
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

    pub(super) fn activate(&mut self) {
        let Some(focus) = self.tabs.view().focus else { return };
        let field = match self.tabs.view().layout.items[focus].clone() {
            Item::Link(href) => return self.follow(&href),
            Item::Media { src, kind } => return self.play(&src, kind),
            Item::Field(i) => i,
        };
        let f = &mut self.tabs.view_mut().page.fields[field];
        match &f.kind {
            Kind::Checkbox => f.checked = !f.checked,
            Kind::Radio => self.tabs.view_mut().page.set_radio(field),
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
        self.tabs.view_mut().refresh(&self.images);
    }

    pub(super) fn submit(&mut self, field: usize) {
        match self.tabs.view().page.submit(field) {
            Ok(req) if matches!(req.url.scheme(), "http" | "https") => self.navigate(req, Nav::Push),
            Ok(req) => self.message = Some(format!("Formulář nejde odeslat na „{}:“", req.url.scheme())),
            Err(e) => self.message = Some(e),
        }
    }

    /// Načte současnou stránku znovu, tentokrát s JavaScriptem. Původní verze zůstane v historii.
    pub(super) fn load_with_js(&mut self) {
        let page = &self.tabs.view().page;
        if !matches!(page.url.scheme(), "http" | "https") {
            self.message = Some("Přes Firefox jde načíst jen webová stránka".into());
        } else if page.request.post.is_some() {
            self.message = Some("Výsledek odeslaného formuláře přes Firefox načíst nejde".into());
        } else {
            let nav = if page.request.js { Nav::Replace } else { Nav::Push };
            self.navigate(Request { url: page.url.clone(), post: None, js: true }, nav);
        }
    }

    pub(super) fn copy_address(&mut self) {
        self.message = Some(match clipboard::copy(self.tabs.view().page.url.as_str()) {
            Ok(true) => "Adresa zkopírována".into(),
            Ok(false) => "Adresa poslána do schránky přes terminál, ne každý to ale umí".into(),
            Err(e) => format!("Adresu se nepodařilo zkopírovat: {e}"),
        });
    }

    pub(super) fn toggle_bookmark(&mut self) {
        let page = &self.tabs.view().page;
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
}
