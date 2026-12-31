//! Klávesy a myš.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::App;
use super::tabs::Nav;
use super::view::Found;
use crate::keys::{self, Action};
use crate::net::{self, Request};
use crate::page::Kind;
use crate::pages::about;
use crate::settings::Setting;
use crate::texts::t;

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
    /// Dotaz, jestli opravdu skončit. `yes` je právě vybraná odpověď.
    Quit { yes: bool },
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
            Mode::Normal => self.key_normal(key),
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
            Mode::Quit { yes } => {
                let yes = *yes;
                self.key_quit(key, yes);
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

    fn key_normal(&mut self, key: KeyEvent) {
        self.message = None;
        let unconfirmed = self.unconfirmed.take();
        let Some(name) = keys::name(key) else { return };
        if let KeyCode::Char(first) = key.code && name.len() == 1 && keys::is_prefix(first) {
            self.mode = Mode::Prefix(first);
        } else if let Some(action) = keys::action(&name) {
            self.act(action, unconfirmed == Some(action));
        }
    }

    /// Druhá klávesa zkratky. Cokoli jiného než písmeno ji zruší.
    fn key_prefix(&mut self, first: char, key: KeyEvent) {
        self.mode = Mode::Normal;
        let KeyCode::Char(second) = key.code else { return };
        if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
            return;
        }
        match keys::action(&format!("{first}{second}")) {
            Some(action) => self.act(action, false),
            None => self.message = Some((t().messages.unknown_shortcut)(&format!("{first}{second}"))),
        }
    }

    /// Provede akci. Nebezpečné jen požádají o potvrzení, dokud nejsou `confirmed` druhým stiskem.
    fn act(&mut self, action: Action, confirmed: bool) {
        let view = self.tabs.view_mut();
        let page = view.step();
        match action {
            Action::Help => self.navigate(about("help"), Nav::Push),
            Action::Quit => self.ask_to_quit(),

            Action::LineDown => view.scroll_by(1),
            Action::LineUp => view.scroll_by(-1),
            Action::HalfDown => view.scroll_by(page / 2),
            Action::HalfUp => view.scroll_by(-page / 2),
            Action::PageDown => view.scroll_by(page),
            Action::PageUp => view.scroll_by(-page),
            Action::Top => view.scroll_to(0),
            Action::Bottom => view.scroll_to(usize::MAX),
            Action::MainContent => match view.layout.main {
                Some(line) => view.scroll_to(line),
                None => self.message = Some(t().messages.no_main_content.into()),
            },
            Action::Search => self.prompt(PromptKind::Search, ""),
            Action::FindNext => self.find(true, false),
            Action::FindPrevious => self.find(false, false),

            Action::Address => self.prompt(PromptKind::Address, ""),
            Action::Command => self.prompt(PromptKind::Command, ""),
            Action::EditAddress => {
                let url = view.page.url.to_string();
                self.prompt(PromptKind::Address, &url);
            }
            Action::NextItem => view.move_focus(true),
            Action::PreviousItem => view.move_focus(false),
            Action::Activate => self.activate(),
            Action::EditField => self.edit_field(),
            Action::Hints | Action::HintsNewTab if view.visible_items().is_empty() => {
                self.message = Some(t().messages.no_link_on_screen.into());
            }
            Action::Hints => self.mode = Mode::Hints { typed: String::new(), new_tab: false },
            Action::HintsNewTab => self.mode = Mode::Hints { typed: String::new(), new_tab: true },
            Action::SubmitForm => match view.focused_field() {
                Some(field) => self.submit(field),
                None => self.message = Some(t().messages.select_field_first.into()),
            },
            Action::Back => self.history(true),
            Action::Forward => self.history(false),
            Action::Home => self.navigate(about("home"), Nav::Push),
            Action::Reload if view.page.request.post.is_some() && !confirmed => {
                self.unconfirmed = Some(action);
                self.message = Some(t().messages.confirm_resend.into());
            }
            Action::Reload => {
                let request = view.page.request.clone();
                self.navigate(request, Nav::Replace);
            }
            Action::JavaScript => self.load_with_js(),
            Action::CopyAddress => self.copy_address(),
            Action::OpenExternal => self.open_external(),
            Action::Cancel => {
                view.focus = None;
                if self.tabs.current_mut().loading.take().is_some() {
                    self.message = Some(t().messages.loading_cancelled.into());
                }
                self.search.clear();
            }

            Action::NewTab => self.prompt(PromptKind::NewTab, ""),
            Action::OpenInBackground => match view.focus {
                Some(item) => self.open_in_background(item),
                None => self.message = Some(t().messages.select_link_first.into()),
            },
            Action::PreviousTab => self.step_tab(false),
            Action::NextTab => self.step_tab(true),
            Action::SwitchTab(to) => self.switch(to),
            Action::CloseTab => self.close_tab(),
            Action::ReopenTab => self.reopen_tab(),

            Action::ToggleBookmark => self.toggle_bookmark(),
            Action::Bookmarks => self.navigate(about("bookmarks"), Nav::Push),
            Action::Images => self.step(Setting::Images, true),
            Action::Wide => self.step(Setting::Wide, true),
            Action::Reader => self.step(Setting::Reader, true),
            Action::Settings => self.mode = Mode::Settings { index: 0 },
            Action::ClearCookies if confirmed => {
                self.message = Some(match self.cookies.clear(&self.agent) {
                    Ok(()) => t().messages.cookies_cleared.into(),
                    Err(e) => (t().messages.cookies_not_cleared)(&e),
                });
            }
            Action::ClearCookies => {
                self.unconfirmed = Some(action);
                self.message = Some(t().messages.confirm_clear_cookies.into());
            }
        }
    }

    /// Skončí, ale více otevřených panelů nezavře bez dotazu.
    fn ask_to_quit(&mut self) {
        if self.tabs.len() > 1 {
            self.mode = Mode::Quit { yes: false };
        } else {
            self.quit = true;
        }
    }

    fn key_quit(&mut self, key: KeyEvent, yes: bool) {
        // Odpověď jde vybrat i prvním písmenem.
        let starts = |answer: &str, c: char| answer.to_lowercase().starts_with(c.to_ascii_lowercase());
        let plain = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => self.mode = Mode::Quit { yes: !yes },
            KeyCode::Enter if yes => self.quit = true,
            KeyCode::Char(c) if plain && starts(t().quit.yes, c) => self.quit = true,
            KeyCode::Enter | KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Char(c) if plain && starts(t().quit.no, c) => self.mode = Mode::Normal,
            _ => {}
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
                    self.message = Some((t().storage.settings_not_saved)(&e));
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
            self.message = Some(t().messages.no_such_number.into());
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
            Found::AlreadyVisible => self.message = Some(t().messages.already_visible.into()),
            Found::Nowhere => self.message = Some((t().messages.not_found)(&self.search)),
        }
    }

    fn confirm(&mut self, kind: PromptKind, text: String) {
        match kind {
            PromptKind::Command if text.trim() == "q" => self.ask_to_quit(),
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
