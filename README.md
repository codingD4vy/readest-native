# Readest Native

Readest without a browser: an EPUB reader in Rust. The desktop app is drawn by GPUI, and book pages are laid out by Blitz and painted by vello_cpu. No webview, no JavaScript.

| | |
| --- | --- |
| `core/` | Everything but the UI: EPUB files, page layout and painting, positions, highlights, the library. `reader::open` runs a book on its own thread, for any UI. |
| `desktop/` | The Windows and Linux app |
| `patches/`, `vendor.sh` | Readest Lite's patches to Blitz, Stylo and Taffy |

## Build

```sh
./vendor.sh                                 # once: fetches the page engine and patches it
cargo run --release -p readest-native       # or: ... -p readest-native -- book.epub
cargo test --release -p readest-core
```

Linux needs `libxkbcommon-x11-dev libwayland-dev libxcb1-dev`. A Windows build must be made on Windows; `.github/workflows/build.yml` makes both.

## Keys

| | |
| --- | --- |
| Turn pages | arrows, Space, Page Up/Down, wheel, or click the left or right third |
| Contents | T |
| Text size, dark mode | + and −, D |
| Select | drag, or double-click a word; then H highlights, Ctrl+C copies |
| Back from a link or jump | Backspace |
| Back to the books | Esc |
| Find a book | type on the shelf |
| Full screen | F11 |

## Compatibility with Readest

Books have the hash Readest gives them, and places are the EPUB CFIs foliate-js writes: `core/tests/data/alice-cfis.mjs` makes 325 of them with Readest's own code, and the tests compare. The library is a folder of its own (`readest-native` in the system's app data folder); Readest's isn't touched.

## Not there yet

Sync, Android, formats other than EPUB, search in a book, notes on highlights, dictionaries, translation, read-aloud, scrolled mode. Vertical and right-to-left books open but are laid out wrong, small kana stand beside their kanji, and tables wider than the page are cut off.

`READEST_NATIVE_TIMES=1` prints how long the shelf and each page took to be drawn; `READEST_NATIVE_HOME` moves the library.

AGPL-3.0, as Readest.
