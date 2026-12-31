//! Texty, které Pavouk ukazuje uživateli. Každý jazyk má vlastní soubor.
//!
//! Další jazyk se přidá jako soubor vedle `cs.rs` a výběr v [`t`]. Na chybějící text i na text se špatným
//! počtem doplňovaných hodnot upozorní překladač.

mod cs;

use std::fmt::Display;

use crate::keys::Action;

/// Texty v jazyce uživatele. Jediné místo, kde se jazyk vybírá.
pub fn t() -> &'static Texts {
    &cs::TEXTS
}

type Text = &'static str;
/// Text, do kterého se doplní hodnota.
type Fill = fn(&dyn Display) -> String;
type Fill2 = fn(&dyn Display, &dyn Display) -> String;

pub struct Texts {
    /// Hlavička `Accept-Language`: v jakém jazyce chce uživatel stránky.
    pub accept_language: Text,
    pub cli: Cli,
    pub screen: Screen,
    pub messages: Messages,
    pub settings: Settings,
    pub help: Help,
    pub pages: Pages,
    pub license: License,
    pub content: Content,
    pub net: Net,
    pub firefox: Firefox,
    pub storage: Storage,
    pub media: Media,
}

/// Příkazová řádka.
pub struct Cli {
    pub usage: Text,
    pub one_page_only: Text,
    pub page_without_address: Text,
    pub width_needs_number: Text,
    pub unknown_option: Fill,
    pub missing_address: Text,
    pub no_article: Text,
    pub needs_terminal: Text,
    pub terminal_failed: Fill,
}

/// Popisky kolem stránky a v oknech nad ní.
pub struct Screen {
    pub audio: Text,
    pub audio_loading: Text,
    pub video: Text,
    pub video_loading: Text,
    pub player_keys: Text,
    /// Místo na obrázek, který se ještě stahuje.
    pub picture: Text,
    /// Značka režimu čtení v záhlaví.
    pub reading: Text,
    pub untitled: Text,
    /// Název panelu, dokud není známá adresa.
    pub loading_tab: Text,
    pub address_prompt: Text,
    pub new_tab_prompt: Text,
    /// Za jménem víceřádkového pole.
    pub new_line_hint: Text,
    /// Stránka se vešla na obrazovku celá.
    pub whole_page: Text,
    pub percent: Fill,
    pub link_number: Fill,
    pub link_number_new_tab: Fill,
    /// Co jde stisknout po `g`, `z` a `y`.
    pub after_g: Text,
    pub after_z: Text,
    pub after_y: Text,
    pub loading: Fill,
    pub loading_firefox: Fill,
    pub on_document: Text,
    pub on_media: Text,
    pub on_field: Text,
    pub on_page: Text,
}

/// Zprávy ve spodním řádku.
pub struct Messages {
    pub unknown_shortcut: Fill,
    pub no_main_content: Text,
    pub no_link_on_screen: Text,
    pub select_field_first: Text,
    pub select_link_first: Text,
    pub confirm_resend: Text,
    pub confirm_clear_cookies: Text,
    pub cookies_cleared: Text,
    pub cookies_not_cleared: Fill,
    pub loading_cancelled: Text,
    pub no_such_number: Text,
    pub already_visible: Text,
    pub not_found: Fill,
    pub not_openable: Text,
    pub opening: Fill,
    /// Jméno programu a chyba.
    pub not_started: Fill2,
    pub no_such_page: Text,
    pub server_error: Fill,
    pub no_such_place: Fill,
    pub invalid_link: Fill,
    pub email_link: Text,
    pub unknown_link: Fill,
    pub no_text_field: Text,
    pub form_target: Fill,
    pub firefox_only_web: Text,
    pub firefox_not_form: Text,
    pub address_copied: Text,
    pub address_sent_to_terminal: Text,
    pub address_not_copied: Fill,
    pub internal_bookmark: Text,
    pub bookmark_added: Text,
    pub bookmark_removed: Text,
    pub opened_in_tab: Fill,
    pub last_tab: Text,
    pub no_closed_tab: Text,
    pub only_links_in_tab: Text,
    pub history_start: Text,
    pub history_end: Text,
    pub reader_on: Text,
    pub reader_on_no_article: Text,
    pub reader_off: Text,
    /// Doplní se možnost z [`Settings::images`].
    pub images: Fill,
}

/// Nabídka nastavení.
pub struct Settings {
    pub title: Text,
    pub keys: Text,
    pub shortcut: Fill,
    pub images: Choices<3>,
    pub wide: Choices<2>,
    pub reader: Choices<2>,
    pub text_video: Choices<2>,
    pub images_only_text: Text,
    pub images_best: Text,
    pub images_text: Text,
    pub images_nothing: Text,
    pub wide_hint: Text,
    pub reader_hint: Text,
    /// Doplní se přepínač pro `mpv`.
    pub video_only_text: Fill,
    pub video_text: Fill,
    pub video_best: Fill,
}

/// Nastavení a popisy jeho možností v pořadí, v jakém se přepínají.
pub struct Choices<const N: usize> {
    pub label: Text,
    pub values: [Text; N],
}

pub struct Help {
    pub title: Text,
    pub key: Text,
    pub action: Text,
    /// Jak se jmenuje mezerník.
    pub space: Text,
    /// Akce, čím dalším se dají vyvolat, a popis. Klávesy se doplní z tabulky zkratek.
    pub rows: &'static [(&'static [Action], Text, Text)],
    /// Odstavce v HTML pod tabulkou.
    pub more_pages: Text,
    pub selecting_text: Text,
}

/// Vnitřní stránky. Texty se vkládají do HTML.
pub struct Pages {
    /// Ukázka všeho, co umí `render` zobrazit.
    pub style: Text,
    pub readme: Text,
    /// Nadpis kapitoly se snímky obrazovky, která se v programu vynechává.
    pub readme_gallery: Text,
    pub new_tab: Text,
    pub search_web: Text,
    pub search: Text,
    pub home_keys: Text,
    pub bookmarks: Text,
    pub no_bookmarks: Text,
    pub error: Text,
    pub not_loaded: Text,
    pub try_again: Text,
    pub image: Text,
    pub not_text: Text,
    pub unknown_type: Fill,
    pub open_elsewhere: Fill,
    pub youtube_video: Text,
}

/// Stránka s licencemi. Texty se vkládají do HTML.
pub struct License {
    pub title: Text,
    pub about: Text,
    /// Doplní se adresa zdrojového kódu.
    pub terms: Fill,
    pub go_to: Text,
    pub gpl: Text,
    pub libraries_link: Text,
    pub libraries: Text,
    pub libraries_about: Text,
    pub library: Text,
    pub version: Text,
    pub license: Text,
    pub rust_library: Text,
}

/// Co Pavouk doplňuje do obsahu cizích stránek, a chyby jejich formulářů.
pub struct Content {
    pub submit: Text,
    pub file_field: Text,
    pub redirect: Fill,
    pub video: Text,
    pub audio: Text,
    pub field_without_form: Text,
    pub form_not_found: Text,
    pub invalid_form_address: Text,
    pub no_uploads: Text,
}

/// Chyby při načítání stránek.
pub struct Net {
    pub unknown_scheme: Fill,
    pub download_failed: Fill,
    /// Pokračování věty z `download_failed`.
    pub download_cancelled: Text,
    pub not_loaded: Fill,
    pub too_many_redirects: Text,
    pub invalid_redirect: Text,
    pub unencrypted_form: Text,
    pub not_file: Fill,
    pub file_too_big: Text,
}

pub struct Firefox {
    pub not_prepared: Fill,
    pub not_connected: Fill,
    pub not_installed: Text,
    pub no_output: Text,
    pub not_started: Text,
    pub connection_failed: Fill,
    pub unknown_error: Text,
    pub no_tab: Text,
    pub invalid_answer: Fill,
    pub script_failed: Fill,
    pub timeout: Text,
}

/// Soubory s daty programu.
pub struct Storage {
    pub no_home: Text,
    /// Totéž jako pokračování věty za dvojtečkou.
    pub no_home_reason: Text,
    pub invalid_path: Text,
    pub bookmarks_not_loaded: Fill,
    pub bookmarks_not_saved: Fill,
    pub bookmarks_not_utf8: Text,
    pub cookies_nowhere: Text,
    pub cookies_not_loaded: Fill,
    pub cookies_not_saved: Fill,
    pub settings_not_loaded: Fill,
    pub settings_not_saved: Fill,
    pub settings_damaged: Fill,
}

/// Zvuk, video a PDF v jiných programech.
pub struct Media {
    pub no_sample: Text,
    pub sample_not_saved: Fill,
    pub not_media: Fill,
    pub document_not_saved: Fill,
    /// Jméno souboru pro dokument, z jehož adresy žádné nevyplývá.
    pub document: Text,
    /// Doplní se jméno programu na stahování.
    pub youtube_failed: Fill,
    /// Doplní se jméno přehrávače.
    pub not_playable: Fill,
    pub playing_audio: Text,
    pub paused: Text,
}
