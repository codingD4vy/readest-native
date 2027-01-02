<div align="center">

# Readest Native

**Your Readest library, in a native app.**

Read EPUBs, reflow PDFs and pick up on another device with your notes and highlights in place.

[**Download**](#download) · [Reading tools](#reading-tools) · [Switching from Readest](#switching-from-readest) · [Build](#build)

<p>
  <img src="docs/library.webp" width="32%" alt="A shelf of classic novels in Readest Native">
  <img src="docs/poem.webp" width="32%" alt="An illustrated edition of Edgar Allan Poe’s A Dream Within a Dream">
  <img src="docs/selection.webp" width="32%" alt="The highlight toolbar in Alice’s Adventures in Wonderland in dark mode">
</p>

<p>
  <img src="docs/memory.svg" width="376" alt="Memory after 30 seconds, Native versus Readest. EPUB 259 vs 655 MiB. PDF 234 vs 743 MiB.">
  <img src="docs/cpu.svg" width="376" alt="CPU time in the first 15 seconds, Native versus Readest. EPUB 1.65 vs 5.55 seconds. PDF 1.38 vs 6.66 seconds.">
</p>

<sub>Ubuntu 24.04 · Median of three runs per book · CPU time includes all reader processes.</sub>

</div>

<details>
<summary><b>Benchmark details, download sizes and comparison with Native 0.3.0</b></summary>

| Book | Reader | RAM after 30 s | CPU time in first 15 s | Idle CPU (% of one core) |
| --- | --- | ---: | ---: | ---: |
| Alice (EPUB) | Readest 0.12.36 | 655 MiB | 5.55 s | 0.93% |
|  | Native 0.3.0 | 260 MiB | 1.59 s | 0.25% |
|  | Native 0.3.1 candidate | 259 MiB | 1.65 s | 0.25% |
| Paper (PDF) | Readest 0.12.36 | 743 MiB | 6.66 s | 1.02% |
|  | Native 0.3.0 | 237 MiB | 1.34 s | 0.25% |
|  | Native 0.3.1 candidate | 234 MiB | 1.38 s | 0.26% |

| Linux x86-64 | Download | Extracted files |
| --- | ---: | ---: |
| Readest 0.12.36 | 176.9 MiB | 386.0 MiB |
| Native 0.3.0 | 67.8 MiB | 159.0 MiB |
| [Native 0.3.1 candidate](https://github.com/codingD4vy/readest-native/commit/38ce6f12bccea333ee5c9b5e54d5f9a3c9251076) | 67.9 MiB | 159.3 MiB |

Sizes exclude system libraries and optional downloads.

**How we measured**

We took the median of three runs per book and reader, rotating the order and using fresh profiles with setup complete. RAM counts each process’s share of physical memory (PSS). CPU time adds up work across the app and its child processes. Idle CPU covers seconds 15–30 with the page open.

All 18 runs showed the books on an Ubuntu 24.04 virtual display at 1280 × 900 with llvmpipe software rendering on an AMD EPYC 9V74. We kept each reader’s defaults. Native showed the EPUB cover and title page together and a wider single PDF page. Readest showed the cover alone and placed the first PDF page on the right side of a spread. These results cover opening those books only. Startup latency, battery life and phone performance need separate tests.

[Measurement script](https://github.com/codingD4vy/readest-native/blob/a9132c988f7a9ae1289f32b04f484e9ae9554167/.github/measure.py) · [Benchmark run](https://github.com/codingD4vy/readest-native/actions/runs/53254861872)

</details>

## Download

**[Get the latest stable release](https://github.com/codingD4vy/readest-native/releases/latest)** · [Release notes](https://github.com/codingD4vy/readest-native/releases) · [Report a bug](https://github.com/codingD4vy/readest-native/issues)

| Platform | Choose this file | Install |
| --- | --- | --- |
| Android 8+ · ARM64 | `.apk` | Open the APK and allow installation. |
| iPhone & iPad · 16+ | `.ipa` | Sign the IPA or add the [SideStore source](https://github.com/codingD4vy/readest-native/releases/latest/download/sidestore.json) once 0.3.1 ships. |
| macOS · Apple silicon | `mac-arm64.zip` | Extract the app. If macOS blocks it, use **Privacy & Security → Open Anyway**. |
| Windows 10 & 11 · x64 | `windows-x86_64.zip` | Extract the entire ZIP and run `readest-native.exe`. Windows may warn about the unsigned app. |
| Linux · x86-64, glibc 2.35+ | `linux-x86_64.tar.gz` | Extract the archive and run `readest-native`. The optional browser needs WebKitGTK 4.1. |

## Reading tools

| Reflow a PDF | Listen to a chapter | Find your place |
| --- | --- | --- |
| Fit a textbook to a narrow screen. Resize the prose while keeping formulas and diagrams as printed. Tap a footnote to read it in place. | Double-tap a word to start Read Aloud. Skip running headers and page numbers, set a sleep timer and bookmark where playback ends. | Drag the progress bar to preview bookmarks. Search within a series, author or collection. On Android, resume a session after the system frees memory. |

<details>
<summary><b>Set up PDF reflow</b></summary>

Choose **View Options → Reflow**. Switch back with **Original PDF**. The gear beside the switch controls math, footnotes and quality for this book.

| Mode | Best for | Download |
| --- | --- | --- |
| **Fast** | Novels and simple pages. Start reading right away. | None |
| **High Accuracy** | Papers, textbooks and mixed layouts. A local model identifies figures, tables and formulas. | [PP-DocLayoutV4](https://huggingface.co/PaddlePaddle/PP-DocLayoutV4_onnx) · 130.5 MiB · Apache 2.0 |

Both modes work offline once set up. Reflow works best with selectable text. Complex notation may stay in the original image and copy as an ellipsis.

- Prepare pages from your reading position. Use **⋮** to rebuild or clear a saved version.
- Manage defaults, downloads and saved pages under **Settings → Mods → PDF Reflow**. Removing the model keeps prepared pages. New pages use Fast until you reinstall the model. Keep the original PDF.
- On narrow screens, enable **Mods → Bottom Bar → PDF Reflow**. Tap to switch views or hold to open settings.

</details>

<details>
<summary><b>Customize the reader in Settings → Mods</b></summary>

Mods stay on this device. Your usual Readest settings keep their familiar locations.

| Customize | Options |
| --- | --- |
| **Appearance** | Keep Readest’s original look, choose Material 3 Expressive with colors from your wallpaper or a cover, or use Liquid Glass. Resize the interface independently of the text. |
| **Glass** | On macOS, iOS and iPadOS 26 or later, **True Liquid Glass** uses Apple’s material on supported surfaces by default. Morphe handles the rest. Turn the option off to use Morphe throughout and adjust its tint and blur. |
| **Motion** | **Animations Redux** adds motion to covers, menus and panels. **Extended Animations** also animates theme changes and the Read Aloud highlight. Both respect reduced motion and turn off on E Ink. |
| **Navigation** | Pan and zoom in books, snap back to 100%, customize the contents panel or swipe the bottom bar to change themes and turn pages. |
| **Read Aloud** | **Clean Read Aloud** joins sentences across pages and filters printed notes and citations. The floating cover player shows chapter progress. |
| **Library** | Hide empty book details without losing access to edit fields. Turn off unused features to hide their buttons, menus and shortcuts. |

</details>

## Switching from Readest

Sign in with your [Readest](https://github.com/readest/readest) account to sync books, reading positions, highlights, notes, settings and statistics. Native keeps a separate local library. Changes you sync can reach your other devices.

> [!NOTE]
> Readest Native is an independent project. Please report issues here. Keep a backup of your library while the app is in active development.

<details>
<summary><b>Account limits, cloud storage and compatibility</b></summary>

- Native counts as a device and may appear as “Unknown device.” Readest’s device limits and paid features still apply.
- WebDAV and S3 folders can be shared with Readest. Google Drive, OneDrive and Dropbox require your own app registration and use a separate folder. Each provider’s settings explain how to register.
- Books from the web open in a separate helper, `readest-browser`. It starts only when needed.
- AI questions use local keyword matching to find passages. Reedy, iCloud sync and scripts inside books are currently unavailable.
- Arabic, Hebrew and Persian text runs right to left. The interface stays left to right.

See [Readest’s documentation](https://readest.com/docs) for shared features.

</details>

## Build

The reader is written in Rust. [GPUI](https://www.gpui.rs) draws the interface, [Blitz](https://github.com/DioxusLabs/blitz) lays out EPUBs, vello_cpu paints the pages and [hayro](https://github.com/LaurenzV/hayro) renders PDFs.

```sh
sh vendor.sh                              # fetch and patch the page engine once
python3 .github/onnx.py target/release    # desktop High Accuracy runtime
cargo run --release -p readest-native     # add  -- book.epub  to open a book
cargo test --release
```

`--profile quick` builds much faster and runs nearly as fast.

<details>
<summary><b>What each system needs</b></summary>

- **Linux** requires `libxkbcommon-x11-dev libwayland-dev libxcb1-dev libasound2-dev libudev-dev`, and `libwebkit2gtk-4.1-dev` for the browser.
- For **Android**, install the SDK and NDK, then run `bash mobile/apk.sh aarch64`. `.github/workflows/android.yml` shows the setup.
- **iPhone and iPad** need a Mac with Xcode 26 and the Rust `aarch64-apple-ios` target. Run `bash ios/build.sh device release` for the unsigned app bundle.
- Build **Windows and macOS** packages on their respective systems. See `.github/workflows/build.yml` for both builds.
- For **books from the web**, run `cargo build --release --manifest-path browser/Cargo.toml`, and put `readest-browser` next to the app.
- For **File Explorer covers**, build `readest_thumbnail.dll` in `explorer/` and place it beside the app. Enable covers in Settings → Behavior.

</details>

<details>
<summary><b>Where things are</b></summary>

| Directory | Contents |
| --- | --- |
| `core/` | Book formats, page layout and rendering, reading positions, search, library and sync |
| `desktop/` | Shared interface for desktop and mobile |
| `mobile/` | Android activity, Read Aloud service, home screen widgets and APK build script |
| `ios/` | iPhone and iPad app bundle, UIKit integration and device builds |
| `windows-renderer/` | Windows integration for the shared renderer and glass effects |
| `browser/`, `explorer/` | The program for books from the web, and the covers in File Explorer |
| `patches/`, `vendor.sh` | Patches to Blitz, Stylo, Taffy, Parley, GPUI and others |

</details>

<details>
<summary><b>How it stays smooth</b></summary>

- `Window::with_moving` repositions a cached image each frame when only the position changes.
- `ui::kept` caches the background underneath moving elements.
- Glass panels that don't overlap can share a drawing pass. The wgpu renderer also caches unchanged backdrops. On macOS, AppKit draws supported glass between two Metal layers. The build translates the Morphe shader to Metal for the fallback.
- While you zoom, the reader scales a preview of the PDF page. When you stop, it renders the visible area at full resolution.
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

Readest Native uses the [AGPL-3.0](LICENSE) and incorporates design, text and background images from [Readest](https://github.com/readest/readest).

Morphe provides the [GPL-3.0 glass effects](licenses/MORPHE-NOTICE.txt). Fonts use the [Open Font License](core/fonts/OFL.txt), except for Roboto Slab, which uses the Apache License. OpenCC’s Chinese dictionaries use Apache 2.0. See the [icon licenses](desktop/assets/icons/README.md) for individual credits.
