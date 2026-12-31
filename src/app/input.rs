//! Klávesy a myš.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::App;
use super::tabs::Nav;
use super::view::Found;
use crate::net::{self, Request};
use crate::page::Kind;
use crate::pages::about;
use crate::settings::Setting;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PromptKind {
    Address,
    /// Adresa zadaná po dvojtečce. Na rozdíl od ostatních rozumí i `q`.
    Command,
    NewTab,
    Search,
    Field(usize),
}

pub(super) struct Prompt {
    pub(super) kind: PromptKind,
    pub(super) text: Vec<char>,
    pub(super) cursor: usize,
}

pub(super) enum Mode {
    Normal,
    /// Čeká se na druhou klávesu zkratky, která začíná tímto písmenem.
    Prefix(char),
    Prompt(Prompt),
    Hints { typed: String, new_tab: bool },
    Select { field: usize, index: usize },
    Settings { index: usize },
}

impl Prompt {
    fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += 1;
    }
}

impl App {
    pub(super) fn event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) => {
                if let Mode::Prompt(p) = &mut self.mode {
                    let multiline = matches!(p.kind, PromptKind::Field(i) if self.tabs.view().page.fields[i].kind == Kind::TextArea);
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

    pub(super) fn prompt(&mut self, kind: PromptKind, text: &str) {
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
                let count = match &self.tabs.view().page.fields[field].kind {
                    Kind::Select(options) => options.len(),
                    _ => 0,
                };
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => *index = (*index + 1).min(count.saturating_sub(1)),
                    KeyCode::Up | KeyCode::Char('k') => *index = index.saturating_sub(1),
                    KeyCode::Home => *index = 0,
                    KeyCode::End => *index = count.saturating_sub(1),
                    KeyCode::Enter => {
                        self.tabs.view_mut().page.fields[field].selected = *index;
                        self.mode = Mode::Normal;
                        self.tabs.view_mut().refresh(&self.images);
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
        let page = self.tabs.view().step();
        match key.code {
            KeyCode::Char('l') if ctrl => self.prompt(PromptKind::Address, ""),
            KeyCode::Char('f') if ctrl => self.tabs.view_mut().scroll_by(page),
            KeyCode::Char('b') if ctrl => self.tabs.view_mut().scroll_by(-page),
            KeyCode::Char('d') if ctrl => self.tabs.view_mut().scroll_by(page / 2),
            KeyCode::Char('u') if ctrl => self.tabs.view_mut().scroll_by(-page / 2),
            KeyCode::Char('t') if ctrl => self.prompt(PromptKind::NewTab, ""),
            KeyCode::Char('w') if ctrl => self.close_tab(),
            KeyCode::PageDown if ctrl => self.step_tab(true),
            KeyCode::PageUp if ctrl => self.step_tab(false),
            KeyCode::Char(c @ '1'..='9') if key.modifiers.contains(KeyModifiers::ALT) => {
                self.switch(c as usize - '1' as usize);
            }
            KeyCode::Char(_) if ctrl || key.modifiers.contains(KeyModifiers::ALT) => {}
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.tabs.view_mut().scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.tabs.view_mut().scroll_by(-1),
            KeyCode::Char('d') => self.tabs.view_mut().scroll_by(page / 2),
            KeyCode::Char('u') => self.tabs.view_mut().scroll_by(-page / 2),
            KeyCode::Char(' ') | KeyCode::PageDown => self.tabs.view_mut().scroll_by(page),
            KeyCode::PageUp => self.tabs.view_mut().scroll_by(-page),
            KeyCode::Char(first @ ('g' | 'z' | 'y')) => self.mode = Mode::Prefix(first),
            KeyCode::Home => self.tabs.view_mut().scroll = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.tabs.view_mut().scroll_to(usize::MAX);
            }
            KeyCode::Char('m') => match self.tabs.view().layout.main {
                Some(line) => {
                    self.tabs.view_mut().scroll_to(line);
                }
                None => self.message = Some("Stránka nemá vyznačený hlavní obsah".into()),
            },
            KeyCode::Tab => self.tabs.view_mut().move_focus(true),
            KeyCode::BackTab => self.tabs.view_mut().move_focus(false),
            KeyCode::Enter => self.activate(),
            KeyCode::Char('h' | 'H') | KeyCode::Left | KeyCode::Backspace => self.history(true),
            KeyCode::Char('l' | 'L') | KeyCode::Right => self.history(false),
            KeyCode::Char('o') => self.prompt(PromptKind::Address, ""),
            KeyCode::Char(':') => self.prompt(PromptKind::Command, ""),
            KeyCode::Char('e') => {
                let url = self.tabs.view().page.url.to_string();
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
            KeyCode::Char('T') => match self.tabs.view().focus {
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
            KeyCode::Char('f' | 'F') if self.tabs.view().visible_items().is_empty() => {
                self.message = Some("Na obrazovce není žádný odkaz".into());
            }
            KeyCode::Char(c @ ('f' | 'F')) => self.mode = Mode::Hints { typed: String::new(), new_tab: c == 'F' },
            KeyCode::Char('s') => match self.tabs.view().focused_field() {
                Some(field) => self.submit(field),
                None => self.message = Some("Nejdřív vyber pole formuláře klávesou Tab".into()),
            },
            KeyCode::Char('r') if self.tabs.view().page.request.post.is_some() && !resending => {
                self.resending = true;
                self.message = Some("Stránka vznikla odesláním formuláře. Odeslat ho znovu? Potvrď dalším r".into());
            }
            KeyCode::Char('r') => self.navigate(self.tabs.view().page.request.clone(), Nav::Replace),
            KeyCode::Char('i') => self.edit_field(),
            KeyCode::Char('J') => self.load_with_js(),
            KeyCode::Char('b') => self.toggle_bookmark(),
            KeyCode::Char('B') => self.navigate(about("bookmarks"), Nav::Push),
            KeyCode::Char('?') | KeyCode::F(1) => self.navigate(about("help"), Nav::Push),
            KeyCode::Char('S') => self.mode = Mode::Settings { index: 0 },
            KeyCode::Esc => {
                if self.tabs.current_mut().loading.take().is_some() {
                    self.message = Some("Načítání zrušeno".into());
                }
                self.tabs.view_mut().focus = None;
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
            ('g', 'g') => self.tabs.view_mut().scroll = 0,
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
        let items = self.tabs.view().visible_items();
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
                self.tabs.view_mut().focus = Some(items[n - 1]);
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
                if matches!(p.kind, PromptKind::Field(i) if self.tabs.view().page.fields[i].kind == Kind::TextArea) {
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

    fn find(&mut self, forward: bool, include_current: bool) {
        if self.search.is_empty() {
            return;
        }
        match self.tabs.view_mut().find(&self.search, forward, include_current) {
            Found::Moved => {}
            Found::AlreadyVisible => self.message = Some("Další výskyty jsou už na obrazovce".into()),
            Found::Nowhere => self.message = Some(format!("„{}“ na stránce není", self.search)),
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
                self.tabs.view_mut().page.fields[i].value = text;
                self.tabs.view_mut().refresh(&self.images);
                // Jediné textové pole (typicky hledání) se Enterem rovnou odešle.
                let f = &self.tabs.view().page.fields[i];
                if f.kind != Kind::TextArea && f.form.is_some() && self.tabs.view().page.text_inputs(i) == 1 {
                    self.submit(i);
                } else {
                    self.tabs.view_mut().move_focus(true);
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
            MouseEventKind::ScrollDown => self.tabs.view_mut().scroll_by(3),
            MouseEventKind::ScrollUp => self.tabs.view_mut().scroll_by(-3),
            MouseEventKind::Down(MouseButton::Left) if self.tab_row.contains((mouse.column, mouse.row).into()) => {
                let column = mouse.column - self.tab_row.x;
                let bar = self.tabs.bar(self.tab_row.width);
                if let Some(hit) = bar.iter().find(|(_, x, w)| (*x..x + w).contains(&column)) {
                    self.switch(hit.0);
                }
            }
            MouseEventKind::Down(button @ (MouseButton::Left | MouseButton::Middle)) => {
                let left = self.left();
                if mouse.row < self.area.y || mouse.row >= self.area.bottom() || mouse.column < left {
                    return;
                }
                let y = self.tabs.view().scroll + (mouse.row - self.area.y) as usize;
                let column = (mouse.column - left) as usize;
                if let Some(item) = self.tabs.view().item_at(y, column) {
                    self.message = None;
                    if button == MouseButton::Middle {
                        return self.open_in_background(item);
                    }
                    self.tabs.view_mut().focus = Some(item);
                    self.activate();
                }
            }
            _ => {}
        }
    }
}
