<p align="center">
  <img src="assets/logo-8bit-napis.png" alt="Logo Pavouka" width="432">
</p>

# Pavouk

Textový prohlížeč webu do terminálu. Je napsaný v Rustu nad knihovnou [Ratatui](https://ratatui.rs) a HTML vykresluje sám, bez CSS a JavaScriptu.

## Funkce

- panely, historie, záložky a hledání na stránce
- formuláře a trvalé cookies
- obrázky PNG, JPEG, GIF a WebP přes sixel, kitty nebo iTerm2 protokol, jinde složené ze znaků
- zvuk a video se po kliknutí přehrají přímo v terminálu přes [mpv](https://mpv.io), bez něj ve výchozí aplikaci
- dokumenty PDF v terminálu přes [tdf](https://github.com/itsjunetime/tdf), když terminál umí zobrazit obrázky, jinak ve výchozí aplikaci
- režim čtení, který z článku nechá jen text bez okolí stránky
- načtení stránky i s JavaScriptem přes headless Firefox
- výpis stránky do prostého textu (`--dump`)

## Podporované systémy

| Systém | Stav |
| --- | --- |
| Linux | podporovaný |
| macOS | podporovaný |
| Windows | v plánu, zatím nejde přeložit |

## Instalace

Potřebuješ aktuální stabilní [Rust](https://www.rust-lang.org/tools/install), na Linuxu navíc vývojové soubory OpenSSL a `pkg-config`. Firefox je volitelný, používá ho jen klávesa `J`, a stejně tak `mpv` pro zvuk a video a `tdf` pro PDF.

V adresáři projektu spusť:

```sh
cargo install --path . --locked
```

## Použití

```sh
pavouk                                   # domovská stránka
pavouk cs.wikipedia.org                  # adresa, soubor nebo hledaný výraz
pavouk --reader cs.wikipedia.org         # spustit v režimu čtení
pavouk --dump --width 80 example.com     # výpis do textu, jde spojit s --reader
pavouk --style                           # ukázka všech stylů a prvků, které umí zobrazit
```

### Ovládání

Stejný přehled zobrazí přímo v programu klávesa `?` nebo `F1`.

**Pohyb po stránce**

| Klávesa | Akce |
| --- | --- |
| `j` / `k`, `↓` / `↑`, kolečko myši | posun po řádcích |
| mezerník nebo `PgDn` / `PgUp` | posun po stránkách |
| `d` / `u` | posun po půlstránkách |
| `g` / `G`, `Home` / `End` | začátek / konec stránky |
| `m` | přeskočit na hlavní obsah |
| `R` | režim čtení: jen článek bez okolí stránky |
| `/`, pak `n` / `N` | hledat na stránce, další / předchozí výskyt |

**Adresy, odkazy a formuláře**

| Klávesa | Akce |
| --- | --- |
| `:`, `Ctrl+L` | zadat adresu nebo hledaný výraz |
| `e` | upravit současnou adresu |
| `Tab` / `Shift+Tab` | další / předchozí odkaz nebo pole |
| `Enter` | otevřít odkaz, upravit pole, stisknout tlačítko |
| `f` | očíslovat odkazy na obrazovce a vybrat číslem |
| `s` | odeslat formulář s vybraným polem |
| `h` / `l`, `←` / `→`, `Backspace` (zpět) | zpět / vpřed |
| `H` | domovská stránka |
| `r` | načíst znovu (výsledek formuláře až druhým stiskem) |
| `J` | načíst stránku přes Firefox i s JavaScriptem |
| `o` | otevřít odkaz (nebo stránku) ve výchozí aplikaci |
| `Esc` | zrušit načítání nebo výběr |

**Panely**

| Klávesa | Akce |
| --- | --- |
| `t`, `Ctrl+T` | nový panel |
| `F` | otevřít odkaz podle čísla v novém panelu na pozadí |
| `T`, prostřední tlačítko myši | otevřít vybraný odkaz / odkaz pod myší v novém panelu na pozadí |
| `,` / `.`, `Ctrl+PgUp` / `Ctrl+PgDn` | předchozí / další panel |
| `Alt+1` až `Alt+9`, kliknutí | přejít na panel |
| `x`, `Ctrl+W` | zavřít panel |
| `X` | vrátit zavřený panel |

**Ostatní**

| Klávesa | Akce |
| --- | --- |
| `b` / `B` | přidat či odebrat záložku / seznam záložek |
| `i` | zapnout nebo vypnout obrázky |
| `w` | přepnout šířku textu |
| `C` `C` | smazat všechny uložené cookies (druhý stisk potvrzuje) |
| `q`, `Ctrl+C` | konec |

Text z terminálu vybereš myší se Shiftem, na macOS v iTerm2 s klávesou Option a v Terminálu s Fn.

### Uložená data

| | Linux | macOS |
| --- | --- | --- |
| Záložky a cookies | `~/.local/share/pavouk` | `~/Library/Application Support/pavouk` |
| Dočasný profil Firefoxu | `~/.cache/pavouk` | `~/Library/Caches/pavouk` |

## Omezení

- Se stránkou načtenou přes `J` už nejde živě pracovat, je to jen snímek po proběhnutí skriptů.
- Chybí podpora CSS, SVG a nahrávání souborů.
- Když je Pavouk na macOS násilně ukončen, může Firefox spuštěný přes `J` zůstat běžet na pozadí.

## Vývoj

```sh
cargo run -- cs.wikipedia.org     # ladicí sestavení
cargo test
cargo clippy --all-targets
```

Ve složce `.vscode` je připravené ladění (F5) a úlohy pro debug i release. Vyžadují rozšíření rust-analyzer a CodeLLDB.

| Soubor | Obsah |
| --- | --- |
| `src/main.rs` | argumenty příkazové řádky a `--dump` |
| `src/app.rs` | rozhraní, panely, historie, záložky |
| `src/net.rs` | stahování, kódování češtiny, adresní řádek |
| `src/page.rs` | DOM, formuláře a jejich odeslání |
| `src/reader.rs` | hledání článku pro režim čtení |
| `src/player.rs` | zvuk, video a PDF v terminálu |
| `src/render.rs` | převod HTML na řádky textu |
| `src/images.rs` | stahování a příprava obrázků |
| `src/js.rs` | načítání přes headless Firefox (WebDriver BiDi) |
| `src/cookies.rs` | trvalé cookies |

## Licence

Copyright (C) 2026 Michal Šára

Pavouk je svobodný software pod licencí [GPL-3.0](LICENSE).
