//! Stránky, které skládá sám Pavouk: domovská, nápověda, README, licence, chyby a upozornění.

use pulldown_cmark::{Options, Parser};
use url::Url;

use crate::bookmarks::Bookmarks;
use crate::net::{Request, Response};
use crate::page::Page;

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

pub fn internal_page(url: Url, bookmarks: &Bookmarks) -> Option<Page> {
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

pub fn error_page(request: Request, error: &str) -> Page {
    let html = format!(
        "<title>Chyba</title><h1>Stránku se nepodařilo načíst</h1><p>{}</p><p>{}</p>
        <p>Klávesou <b>r</b> to zkusíš znovu.</p>",
        escape(request.url.as_str()),
        escape(error)
    );
    let url = request.url.clone();
    Page::new(request, Response { url, status: 0, html, pdf: None })
}

pub fn about(name: &str) -> Request {
    Request::get(Url::parse(&format!("about:{name}")).expect("platná vnitřní adresa"))
}

/// Samotný obrázek se zobrazí jako stránka, která ho obsahuje.
pub fn image_page(url: &Url) -> String {
    let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    let name = escape(if name.is_empty() { "Obrázek" } else { &name });
    format!("<title>{name}</title><img src=\"{}\" alt=\"{name}\">", escape(url.as_str()))
}

pub fn binary_notice(url: &Url, mime: &str) -> String {
    format!(
        "<title>Netextový obsah</title><h1>Netextový obsah</h1>\
         <p>Typ <b>{}</b> neumím v terminálu zobrazit.</p>\
         <p>Klávesami <b>gx</b> ho otevřeš ve výchozí aplikaci: {}</p>",
        escape(mime),
        escape(url.as_str())
    )
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player;
    use crate::render::{Item, line_text, render};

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
        let page = internal_page(about("home").url, &Bookmarks::load(None).0).unwrap();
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
        let page = internal_page(about("readme").url, &Bookmarks::load(None).0).unwrap();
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
        let page = internal_page(about("style").url, &Bookmarks::load(None).0).unwrap();
        let items = render(&page, 80, None, true, None).items;
        let samples: Vec<_> = items.iter().filter_map(|i| if let Item::Media { src, .. } = i { Some(src) } else { None }).collect();
        let (internal, web): (Vec<_>, Vec<_>) = samples.into_iter().partition(|s| s.starts_with("about:"));
        assert_eq!(internal.len(), 3);
        assert!(internal.iter().all(|s| player::sample(s.strip_prefix("about:").unwrap()).is_some()));
        assert_eq!(web, ["https://www.youtube.com/watch?v=Vq2Ndje2YJo"]);
    }
}
