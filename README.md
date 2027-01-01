<div align="center">

# Readest Native

**[Readest](https://github.com/readest/readest) without the browser.** The same library, reader and sync, rebuilt as a native app in Rust.

[![Release](https://img.shields.io/github/v/release/codingD4vy/readest-native?color=2f6f5e)](https://github.com/codingD4vy/readest-native/releases/latest)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-2f6f5e)](LICENSE)
![Android, Windows, Linux, macOS](https://img.shields.io/badge/Android_%C2%B7_Windows_%C2%B7_Linux_%C2%B7_macOS-555)

[Download](#download) · [What's different](#whats-different) · [Mods](#mods) · [Build](#build)

<img src="docs/screens.webp" alt="The same book in Liquid Glass and in Material 3 Expressive" width="880">

</div>

> [!NOTE]
> **Unofficial.** The makers of Readest don't make or support this app, so please report its bugs here and not to them. It is early: keep a backup of a library you care about.

## What's different

Readest is a web app in a window. This one draws everything itself.

| | |
| --- | --- |
| **No webview, no JavaScript** | The interface is drawn on the GPU by [GPUI](https://www.gpui.rs). EPUB pages are laid out by [Blitz](https://github.com/DioxusLabs/blitz) and painted by vello_cpu, PDF pages are painted by [hayro](https://github.com/LaurenzV/hayro). |
| **Made for 120 Hz** | What moves is moved as a picture instead of being drawn again, and when nothing moves, nothing is drawn. PDFs stay under your fingers while you zoom, and sharpen when you let go. |
| **Three looks** | Readest's own, Liquid Glass, or Google's Material 3 Expressive, each with its own icons, shapes and motion. |
| **Mods** | Things Readest doesn't have, all off until you turn them on. |

**What stays the same:** the screens, words and keys follow Readest's, and so do its features. Sign in and your books, places, highlights, notes, settings and statistics are the same in both apps. Book hashes, page numbers and positions match Readest's, checked against its own code. For how a feature works, [Readest's documentation](https://readest.com/docs) mostly applies here too.

## Mods

Under **Settings → Mods**. They stay on the device and don't sync.

### Looks

- **Liquid Glass**: bars, menus and sheets bend, blur and light what is behind them, while what you read stays solid. On macOS 26 and later, **True Liquid Glass** is on by default under **Settings → Mods → Glass**. It uses Apple's system effect for supported panels. Turn it off to use Morphe glass everywhere. The tint and blur sliders adjust Morphe glass, which also handles unsupported panels and older systems.
- **Material 3 Expressive**: Material You colors from your wallpaper, the book's cover or the theme, with floating toolbars, connected buttons and shapes that react to a press.
- **Interface Size**: menus and the library from 70 to 160 %, without changing the book's text.

### Motion

- **Animations Redux**: a cover grows into its book and goes back into it, books fly to their places when the shelf is sorted, and menus grow out of what you pressed. All of it runs on springs that can be turned back halfway.
- **Extended Animations**: whole-window transitions for themes and layouts, and a Read Aloud highlight that glides from word to word.

Both follow the system's reduced motion setting, and are off on E-Ink.

### Reading

- **Clean Read Aloud**: skips page numbers, running headers, footnotes and citation marks, even in PDFs, and reads a sentence whole when it crosses a page.
- **Read Aloud as a cover**: a small floating player with a ring for the chapter. Swipe it sideways to skip, down to pause.
- **Snap to 100%** and **Quick Pinch to 100%**: zoom catches at full width, and a quick pinch takes you back to it.
- **Swipe the bottom bar**: change themes or turn pages by swiping a button.
- **Contents Style**: the table of contents as your theme, Readest, Chrome or Firefox has it.
- **Features**: turn off what you don't use, and its buttons, menus and shortcuts go away.

## Good to know

A few things work differently from Readest:

- **It counts as a device** of your Readest account, listed as "Unknown device". Readest's limits and paid features apply as they do there.
- **Google Drive, OneDrive and Dropbox** need an app you register yourself (their settings pages say how), so that folder isn't shared with Readest. WebDAV and S3 folders are.
- **Books from the web** open in a small separate program, `readest-browser`, that starts only for this.
- **Asking the AI about a book** finds passages by their words, on your device, not by meaning.
- **Arabic, Hebrew and Persian** are written from right to left, but the screens aren't mirrored.
- **Not there:** iCloud sync, scripts in books, and Readest's experimental AI search (Reedy).

### PDF reflow

Open a PDF and choose **View Options → Reflow**. Choose **Original PDF** to switch back. The gear beside the switch opens this PDF’s settings in either view. You can change the quality, math and footnotes, download the model, or prepare pages from your reading position. The **⋮** menu lets you rebuild or clear the selected quality.

To add a shortcut, turn on **Settings → Mods → Bottom Bar → PDF Reflow**. In a phone or narrow window, tap the book icon to switch views. Hold or right-click it to open settings. It only appears for PDFs.

Fast works without a download. High Accuracy uses [PP-DocLayoutV4](https://huggingface.co/PaddlePaddle/PP-DocLayoutV4_onnx) (Apache 2.0, 130.5 MiB) on your device to help separate printed formulas, figures and tables. Selection and Read Aloud can use the surrounding prose in either mode. Complex notation stays in the picture and may appear as an ellipsis when copied.

Use **Settings → Mods → PDF Reflow** for device defaults, the High Accuracy model and all saved reflows. Removing the model keeps prepared pages. Keep the source PDF available. Unprepared pages use Fast when the model is absent.

## Download

Get it from the **[latest release](https://github.com/codingD4vy/readest-native/releases/latest)**. The app tells you when there is a newer one.

| System | File | |
| --- | --- | --- |
| **Android** 8+, 64-bit ARM | `.apk` | Open it on the phone and allow the install |
| **Windows** 10 or 11 | `windows-x86_64.zip` | Unpack all of it, then start `readest-native.exe`. It is unsigned, so Windows may warn: *More info → Run anyway* |
| **Linux** x86-64, glibc 2.35+ | `linux-x86_64.tar.gz` | Unpack it, then start `readest-native`. `readest-browser` needs WebKitGTK 4.1 |
| **macOS** on Apple chips | `mac-arm64.zip` | Unsigned, and not yet tried by hand: *System Settings → Privacy & Security → Open Anyway* |

Your library is kept in a folder of its own. Readest's isn't touched.

## Build

```sh
sh vendor.sh                              # once: fetches the page engine and patches it
python3 .github/onnx.py target/release    # desktop High Accuracy runtime
cargo run --release -p readest-native     # add  -- book.epub  to open a book
cargo test --release
```

`--profile quick` builds much faster and runs nearly as fast.

<details>
<summary><b>What each system needs</b></summary>

- **Linux:** `libxkbcommon-x11-dev libwayland-dev libxcb1-dev libasound2-dev libudev-dev`, and `libwebkit2gtk-4.1-dev` for the browser
- **Android:** the SDK and NDK, then `bash mobile/apk.sh aarch64`. `.github/workflows/android.yml` shows the setup
- **Windows and macOS:** build on the system itself. `.github/workflows/build.yml` makes both
- **Books from the web:** `cargo build --release --manifest-path browser/Cargo.toml`, and put `readest-browser` next to the app
- **Covers in File Explorer (Windows):** `explorer/` builds `readest_thumbnail.dll`, which goes next to the app. Turn it on in Settings → Behavior

</details>

<details>
<summary><b>Where things are</b></summary>

| | |
| --- | --- |
| `core/` | Everything but the interface: books, page layout and painting, positions, search, the library, sync |
| `desktop/` | The interface, on every system |
| `mobile/` | Android's own parts: the activity, the Read Aloud service, the home screen widgets, the APK script |
| `windows-renderer/` | Has Windows draw with the renderer of the other systems, so that it has the glass, too |
| `browser/`, `explorer/` | The program for books from the web, and the covers in File Explorer |
| `patches/`, `vendor.sh` | Patches to Blitz, Stylo, Taffy, Parley, GPUI and others |

</details>

<details>
<summary><b>How it stays smooth</b></summary>

- What moves without changing isn't drawn again: `Window::with_moving` asks where it is for each frame and moves its picture.
- What lies still under something that moves is kept as a picture (`ui::kept`).
- Glass panels that don't overlap can share a drawing pass. The wgpu renderer also caches unchanged backdrops. On macOS, AppKit draws supported glass between two Metal layers. The build translates the Morphe shader to Metal for the fallback.
- PDF pages have a small picture under them that covers any zoom, so only the parts you see are painted sharp, and only once your fingers rest.
- Work that takes longer than a frame waits for an animation to end.

</details>

<details>
<summary><b>Testing and measuring</b></summary>

- `READEST_NATIVE_HOME=DIR` uses another library, and `READEST_NATIVE_TIMES=1` prints how long pages and the shelf take to draw.
- With `--features profiler`, `READEST_NATIVE_DRIVE=FILE` runs the steps in a file and times each one, and `READEST_NATIVE_FRAMES=1` lists every frame. `desktop/sweep` has such files, and a script that makes a library of 3,000 books.
- `core/tests/sync.rs` syncs several devices through a self-hosted Readest server. `READEST_SERVER` names its `server.json`.
- `cargo run -p readest-core --example screen -- BOOK OUT.png` paints a page to a file.

</details>

## License

[AGPL-3.0](LICENSE), as Readest, whose design, words and background pictures this uses.

The glass comes from Morphe under the GPL-3.0 ([notice](licenses/MORPHE-NOTICE.txt)), the fonts are under the [Open Font License](core/fonts/OFL.txt) and, for Roboto Slab, the Apache License, OpenCC's Chinese dictionaries are under the Apache License 2.0, and the icons are under [their own licenses](desktop/assets/icons/README.md).
