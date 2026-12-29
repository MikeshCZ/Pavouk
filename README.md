<p align="center">
  <img src="assets/logo.png" alt="Logo Pavouka" width="180">
</p>

# Pavouk

Textový prohlížeč webu do terminálu. Je napsaný v Rustu nad knihovnou [Ratatui](https://ratatui.rs) a HTML vykresluje sám, bez CSS a JavaScriptu.

## Funkce

- panely, historie, záložky a hledání na stránce
- formuláře a trvalé cookies
- obrázky PNG, JPEG, GIF a WebP přes sixel, kitty nebo iTerm2 protokol, jinde složené ze znaků
- načtení stránky i s JavaScriptem přes headless Firefox
- výpis stránky do prostého textu (`--dump`)

## Podporované systémy

| Systém | Stav |
| --- | --- |
| Linux | podporovaný |
| macOS | podporovaný |
| Windows | v plánu, zatím nejde přeložit |

## Instalace

Potřebuješ aktuální stabilní [Rust](https://www.rust-lang.org/tools/install), na Linuxu navíc vývojové soubory OpenSSL a `pkg-config`. Firefox je volitelný, používá ho jen klávesa `J`.

V adresáři projektu spusť:

```sh
cargo install --path . --locked
```

## Použití

```sh
pavouk                                   # domovská stránka
pavouk cs.wikipedia.org                  # adresa, soubor nebo hledaný výraz
pavouk --dump --width 80 example.com     # výpis do textu
```

### Ovládání

| Klávesa | Akce |
| --- | --- |
| `?` | úplná nápověda |
| `:` | zadat adresu nebo hledaný výraz |
| `f` / `F` | otevřít odkaz podle čísla / v novém panelu |
| `Tab`, `Enter` | přejít na další odkaz nebo pole, otevřít |
| `h` / `l` | zpět / vpřed |
| `/` | hledat na stránce |
| `b` / `B` | přidat či odebrat záložku / seznam záložek |
| `t` / `x` | nový panel / zavřít panel |
| `,` / `.` | předchozí / další panel |
| `J` | načíst stránku přes Firefox i s JavaScriptem |
| `i` | zapnout nebo vypnout obrázky |
| `o` | otevřít ve výchozí aplikaci |
| `C` `C` | smazat všechny uložené cookies |
| `q` | konec |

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
| `src/render.rs` | převod HTML na řádky textu |
| `src/images.rs` | stahování a příprava obrázků |
| `src/js.rs` | načítání přes headless Firefox (WebDriver BiDi) |
| `src/cookies.rs` | trvalé cookies |

## Licence

Copyright (C) 2026 Michal Šára

Pavouk je svobodný software pod licencí [GPL-3.0](LICENSE).
