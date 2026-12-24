# Readest Native

**Unofficial.** This is not made or supported by the makers of [Readest](https://github.com/readest/readest), so please don't take its bugs to them. It is early: keep a backup of a library you care about.

Readest without a browser, in Rust: its library, reader, settings and sync, for EPUB and PDF, with shelves, custom themes, drawing on pages and Read Aloud. The desktop app is drawn by GPUI. Pages of EPUBs are laid out by Blitz and painted by vello_cpu, pages of PDFs are painted by hayro. No webview, no JavaScript. The screens, words, icons and colors follow Readest's nightly (`f1a5861`).

| | |
| --- | --- |
| `core/` | Everything but the UI: books, page layout and painting, positions, highlights, search, the library, sync. `reader::open` and `sync::Sync` run on threads of their own, for any UI. |
| `desktop/` | The Windows and Linux app |
| `patches/`, `vendor.sh` | Patches to Blitz, Stylo and Taffy: those of Readest Lite, and hyphenation |

## Build

```sh
sh vendor.sh                                # once: fetches the page engine and patches it
cargo run --release -p readest-native       # or: ... -p readest-native -- book.epub
cargo test --release
```

Linux needs `libxkbcommon-x11-dev libwayland-dev libxcb1-dev libasound2-dev`. A Windows release must be built on Windows; `.github/workflows/build.yml` makes both.

`cargo build --profile quick` is much faster to build and nearly as fast to run.

## Keys

They are Readest's.

| | |
| --- | --- |
| Turn pages | arrows, Space, Page Up/Down, H and L, wheel, or click the sides of the page |
| Chapters | Alt and an arrow |
| Start, end | Home, End |
| Header and footer | Enter, or click the middle of the page |
| Sidebar, search, bookmark | S, Ctrl+F, Ctrl+B |
| Highlight, underline, note, copy | Ctrl+H, Ctrl+U, Ctrl+N, Ctrl+C with text selected |
| Back and forward after a jump | Shift+H, Shift+L |
| Read Aloud: start or stop, pause | T, Space |
| Read Aloud: next or previous sentence, paragraph | Ctrl+] or Ctrl+[, with Shift for paragraphs |
| Read Aloud from the selection | Ctrl+R |
| Text size, or a PDF's zoom | Ctrl and +, −, 0 |
| Settings | Shift+F or Ctrl+, |
| Full screen, close the book, quit | F11, Ctrl+W, Ctrl+Q |

## Sync

Sign in from the menu at the top right: with a code in the browser (the way Readest's e-readers sign in, and the one for Google, Apple, GitHub and Discord accounts), or with an email and a password. Then the shelf, covers, groups, progress, highlights, notes and bookmarks are kept the same on all devices, by Readest's own rules: field by field, the last change wins, and of two places in a book the one further on.

- It is one more device of the account. Readest allows three on its free plan, and asks which to sign out when there are more. Its list calls this one "Unknown device".
- Books added before signing in stay on this computer until **Upload** or **Upload All** is chosen.
- Books in other formats are on the shelf, but can't be opened yet.
- The sign-in is kept in `account.json` in the library's folder, readable by its owner only. The password is not kept.

`core/tests/sync.rs` syncs two devices through a Readest server, which `READEST_SERVER` names: a `server.json` with the addresses of one that is self-hosted. In the library's folder, that file points the app to it too.

## Read Aloud

The voices are Readest's online ones, asked for through its own server, so they need a sign-in and a connection.

## Compatibility with Readest

Books have the hashes Readest gives them, page numbers count as Readest's do, and places are the EPUB CFIs foliate-js writes: `core/tests/data/alice-cfis.mjs` makes 325 of them with Readest's own code, and the tests compare. The library is a folder of its own (`readest-native` in the system's app data folder); Readest's isn't touched.

## Not there yet

- An Android app. The core is meant for it too; its screens are to be written.
- Paragraph mode, speed reading, and auto scroll over pages that turn (it works in scrolled mode)
- Dictionaries, translation, proofreading
- Of Settings: the Language, Integrations and AI pages; shortcuts and the toolbar to customize; the reading ruler, code and dialogue highlighting; the voice library, media controls and audio cache of Read Aloud
- Of the menus: reading statistics, vocabulary, and Advanced Settings (backup, moving the library, the cache and the PIN work in the core, without screens yet); for PDFs split pages
- Of Read Aloud: voices without a connection, audio kept for offline use, voice previews and favorites
- The notebook, editing a book's details, OPDS catalogs, the image viewer
- MOBI, AZW3, FB2, CBZ, TXT and Markdown
- Vertical and right-to-left books open, but are laid out wrong. Small kana stand beside their kanji, and tables wider than the page are cut off.
- KOReader doesn't follow the places read here

## For developers

`READEST_NATIVE_TIMES=1` prints how long the shelf and each page took to be drawn; `READEST_NATIVE_HOME` moves the library. `cargo run -p readest-core --example screen -- BOOK OUT.png` paints a screen of a book to a file.

AGPL-3.0, as Readest. The fonts are under the Open Font License and, Roboto Slab, the Apache License (`core/fonts/OFL.txt`), the background pictures are Readest's, the icons under the licenses in `desktop/assets/icons/README.md`.
