# Readest Native

**Unofficial.** This is not made or supported by the makers of [Readest](https://github.com/readest/readest), so please don't take its bugs to them. It is early: keep a backup of a library you care about.

Readest without a browser, in Rust: its library, reader, settings and sync, for EPUB, PDF, MOBI, AZW3, FB2, CBZ, TXT and Markdown, with shelves, custom themes, drawing on pages, dictionaries, a vocabulary, translation of a passage or of the whole book in place, quote cards, watched folders, statistics and Read Aloud. The apps are drawn by GPUI. Pages of EPUBs are laid out by Blitz and painted by vello_cpu, pages of PDFs are painted by hayro. No webview, no JavaScript. The screens, words, icons and colors follow Readest's nightly (`c22a4fe3`).

| | |
| --- | --- |
| `core/` | Everything but the UI: books, page layout and painting, positions, highlights, search, the library, sync. `reader::open` and `sync::Sync` run on threads of their own, for any UI. |
| `desktop/` | The app for Windows, Linux and Macs, and the screens of the one for Android |
| `mobile/` | What is Android's own: its activity, the service that reads aloud, the widgets for the home screen, and the script that makes the APK |
| `patches/`, `vendor.sh` | Patches to Blitz, Stylo, Taffy, Parley, GPUI, its renderer, gpui-mobile, cosmic-text and vello_common |

## Download

The files are on the [releases page](https://github.com/codingD4vy/readest-native/releases/latest), and the app tells when there is a newer one.

| | |
| --- | --- |
| Android 8 or later, 64-bit ARM | the `.apk`: open it on the phone, and let the browser install apps when it asks |
| Windows 10 or 11 | the `-windows.zip`: unpack all of it into one folder and start `readest-native.exe`. Nobody signs it, so Windows may warn: More info, Run anyway |
| Linux (x86-64, glibc 2.35 or later) | the `-linux.tar.gz`: unpack it and start `readest-native`. `readest-browser`, for books from the web, needs WebKitGTK 4.1 |
| Macs with an Apple chip | the `-mac.zip`. It was never tried by hand and nobody signs it: the first time, allow it in System Settings, Privacy & Security, Open Anyway |

## Build

```sh
sh vendor.sh                                # once: fetches the page engine and patches it
cargo run --release -p readest-native       # or: ... -p readest-native -- book.epub
cargo build --release --manifest-path browser/Cargo.toml   # readest-browser, for books from the web: put it next to the app
cargo test --release
```

Linux needs `libxkbcommon-x11-dev libwayland-dev libxcb1-dev libasound2-dev libudev-dev`, and `libwebkit2gtk-4.1-dev` for the browser. On Windows `explorer/` builds `readest_thumbnail.dll`, which shows covers in File Explorer once that is turned on in Settings, Behavior; it goes next to the app, too. A Windows release must be built on Windows, and one for Macs on a Mac; `.github/workflows/build.yml` makes all three. The Mac app (for Apple chips) is new and was never tried by hand; it is signed by nobody, so a Mac opens it only after System Settings, Privacy & Security, Open Anyway.

For Android, `bash mobile/apk.sh aarch64` makes an APK. It has two widgets, a shelf and the book that is read now. It needs the Android SDK and NDK; `.github/workflows/android.yml` shows how.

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
| Mark a highlight's text wherever it is in the book | the button with the check mark, between a highlight's styles and colors |
| Back and forward after a jump | Shift+H, Shift+L |
| Read Aloud: start or stop, pause | T, Space |
| Read Aloud: next or previous sentence, paragraph | Ctrl+] or Ctrl+[, with Shift for paragraphs |
| Read Aloud from the selection | Ctrl+R |
| Find in the book as in Vim, then go on or back; pull the selection's end | /, then N or Shift+N; H J K L, W B E, 0 $ ( ) { }, O |
| Text size, or a PDF's zoom | Ctrl and +, −, 0 |
| Settings | Shift+F or Ctrl+, |
| Full screen, close the book, quit | F11, Ctrl+W, Ctrl+Q |

## Sync

Sign in from the menu at the top right: with a code in the browser (the way Readest's e-readers sign in, and the one for Google, Apple, GitHub and Discord accounts), or with an email and a password. Then the shelf, covers, groups, progress, highlights, notes and bookmarks are kept the same on all devices, and so are settings, statistics, looked-up words, fonts, background images, dictionaries and catalogs, by Readest's own rules: field by field, the last change wins, and of two places in a book the one further on.

- It is one more device of the account. Readest allows three on its free plan, and asks which to sign out when there are more. Its list calls this one "Unknown device".
- Books added before signing in stay on this computer until **Upload** or **Upload All** is chosen.
- **Sync Settings** has a switch for each kind. Fonts stay in the cloud until they are chosen, as in Readest.
- Names and passwords for catalogs, KOReader and Readwise only sync once **Credentials** is turned on. They are encrypted with a sync passphrase before they leave the device. The passphrase isn't kept: the keys made from it are, in `sync-keys.json`, readable by its owner only.
- The sign-in is kept in `account.json` in the library's folder, readable by its owner only. The password is not kept.

`core/tests/sync.rs` syncs two devices through a Readest server, which `READEST_SERVER` names: a `server.json` with the addresses of one that is self-hosted. In the library's folder, that file points the app to it too.

## X-Ray

Who and what a book is about, up to the page you are on: characters, places, terms, how they relate and what happened, each backed by a quote. An AI reads the book for it, Readest's with your account or a service of your own (Settings, Language, Dictionaries, **X-Ray**). It shows in the notebook, with lookups, from the selection's toolbar, or as underlined names in the text. Earlier books of a series count, too. It is kept in Readest's format and syncs with it as Book Data, as does who speaks in a book for Multi-role Narration.

## Talking about a book

With an AI service of your own and **Enable AI Assistant** (Settings, AI Services) the notebook has a tab to ask about the book. It is given what fits from the pages you have read, and names those places. The passages are found by their words, on your device; Readest's search by meaning, and its agent, aren't there.

## A server of your own

On Android the vocabulary goes to **AnkiDroid** and back: Sync adds a note for each word you are learning, with its sentence, a voice and what a dictionary of your choice says, words that Anki counts as mature become mastered, and other decks can be taken in. Card profiles say which deck, note type and fields the words of a language or a book get. As in Readest it is one of the paid features.

Settings, Integrations also has the places where you keep what you read. How far you are and your highlights go to **Hardcover** and **NeoDB**, how far you are to **Pagebound**, finished chapters of a manga series to **AniList**, highlights and notes to a page for each book in a **Notion** database, and to a note for each book in an **Obsidian** vault. With **BookOrbit** and **Grimmory**, library servers of your own, the place, highlights, notes and bookmarks go both ways, and the status and reading times go there. Hardcover, NeoDB and Notion are joined with an access token from their site, AniList with a client of your own (the page says how), Pagebound with your email address and password, of which only the sign-in is kept. Which book is meant there can be put right with Link Book in the book's menu. BookOrbit's library can be on the shelf, too, and its audiobooks play from there; one that a book has becomes its narrator by itself. The button beside the page's title opens **Data Flow**: what each of these brought and took on this device, and whether it answers. How a note looks in Notion can be a template of your own.

Settings, Integrations, **Cloud Sync** keeps the library, the places and the notes on a WebDAV server or in a bucket that speaks S3 (Cloudflare R2, AWS, MinIO, Backblaze), too, the books' files if you want that, and your own fonts. It is the folder that Readest itself writes (`Readest/library.json` and `Readest/books/`), so both apps can share it. As in Readest it is one of the paid features. The addresses and passwords stay on this device, and are in a backup only if you ask for that. **Google Drive**, **OneDrive** and **Dropbox** do the same through a small app that you register there yourself, for which their pages in Settings say how: Readest's own registration carries its name and isn't used here. So that folder is shared by your devices with Readest Native, but not with Readest. Not there: iCloud.

## Read Aloud

The voices are Readest's online ones, asked for through its own server, so they need a sign-in and a connection. The voices that the system has itself are there, too, and need neither: a phone's, those of Windows and of a Mac, and on Linux eSpeak's, if `espeak-ng` is installed. They also read when nothing is heard of the others. With Readest's paid features, voices of your own services can read, too: OpenAI's and what speaks like it (such as Kokoro on your own computer), ElevenLabs, Fish Audio and MiMo.

A book that brings its own narrator (EPUB 3 Media Overlays) is read by that recording, with each part marked as it is heard; under Voice another can read it. The outer buttons can skip by seconds there: **Skip Interval**, under Speed.

**Audiobooks**: an M4B file goes on the shelf like any other book and opens in a player with its chapters, speed and sleep timer; it plays on when you leave it, and the system's media keys work it. Settings, Integrations, **Audiobookshelf** puts the audiobooks, podcasts and ebooks of a server of yours on the shelf, played from there or downloaded, with one place on both sides. An audiobook in an OPDS catalog has a Play button. And **Pair Audiobook** in an open book's menu makes a recording its narrator: pick the audio files, or an audiobook of the server, say which chapter is which, and Read Aloud plays it and turns the pages. Where in a chapter it is, is told by the length of the text, so a page may turn a little early or late.

With Readest's paid features, **Offline Audio** in the player fetches chapters ahead, one after the other, so that they can be heard without a connection. It goes on after the book is closed, and the next time the app starts. For books that aren't open there is **Audio** among the buttons for selected books, and **Audio Downloads** in the library's menu lists what is still to come.

**Multi-role Narration**, under Voice in the player, gives a book's characters voices of their own. A quote is read by whoever is named next to it, in any language, going by punctuation and names alone; above each sentence in the player the name says who that is, and picks someone else. With an AI service of your own (one of Readest's paid features) *Find Speakers* asks it about the quotes that have no name next to them, and adds the people it finds. It sends that service the text around those quotes.

## Translation

**Word Lens** (Settings, Language) shows a short hint in your language above the words that are hard for you, by the level you choose. The hints for a pair of languages are fetched once, from Readest. A tap on such a word opens the dictionaries. Words marked as learned always have a hint, and those marked as known never. For Chinese books, words are told apart by a simpler rule than Readest's.

The button in a book's header puts a translation under each paragraph, or in its place. It is DeepL's, asked for through Readest's own server, so it needs a sign-in. What was translated is kept in the library's folder (`Cache/translations`) and is not asked for again. Its font, size, color and strength are in Settings, Language, and Read Aloud can read the book, the translation or both. Where Readest has its paid features, your own services can do it instead: DeepL with your own key, or any AI that speaks as OpenAI's does, one on your own computer, too, with prompts of your own. They are asked straight from the device, they sync as in Readest, and an AI can explain words in the Context Dictionary as well.

Simplified Chinese can be read as traditional and the other way around, with OpenCC's dictionaries. That setting is there for who has a system or a book in Chinese, Japanese or Korean.

## Vertical books

Japanese and Chinese books whose lines go down are shown so, with the title at the right of the page, where the reader is at its left, and two pages beside each other in a wide window, the right one first. Settings, Layout, Writing Mode has any such book go down or across, and can put a double frame around the text. Readings (furigana) are over their letters, in lines of either kind. The page engine only knows lines that go across, so such a page is laid out lying on its side and turned as it is painted, with the letters that stand upright turned back (`PageStyle::vertical`, `patches/blitz-vertical.diff`); `core/src/reader/upright.rs` turns what is asked about a point and what is told of one.

## Parallel Read

**Parallel Read** in an open book's menu puts another book beside it, or the same one again, in the same window; on a phone held upright, one above the other. What parts two can be pulled. Their pages go together, chapter by chapter, until **Exit Parallel Sync**; **Enter Parallel Sync** ties them again from the chapters they are at then. The sidebar and the notebook are for one of them: the one they were opened from last.

## Feeds and web pages

**From Feed URL** makes a book of an RSS, Atom or JSON feed, or of the one that a page names, with a chapter for each article. New ones are fetched when it is opened and are there the next time. An article that the feed has only the beginning of is taken from its page. Pictures are kept with it, so it can be read without a connection. As in Readest, there is no file of it: the cloud keeps its address, and every device makes the book itself.

A catalog can be watched for new books, every five minutes while the app runs: with **Show** it tells how many there are, with **Download** they are fetched, and with **Download updated items again** once more when the catalog says they are newer.

**From Web Novel** makes a book of a novel's chapters: from the page that lists them it finds their names and order, you choose which to have, and they are fetched, four at a time, with their pictures. A chapter that only a script fills is shown to the browser first, unseen; and where a site wants you to sign in, **Sign in with Browser** opens it there: go to the list of chapters and press **Use Chapter List**. A chapter that can't be had gets a page that says so.

**From Web Browser** opens a site in a window of the system's own browser (WebKitGTK on Linux, WebView2 on Windows, WebKit on a Mac, the web view on Android). Books you download there are added to the library, those in a zip file, too, and **Clip Page** keeps the page you see as a book, also one behind a sign-in. Sites can be saved in the list. Covers are found the same way: Search Book Covers opens a picture search, where you pick one. On a computer the browser is a small program of its own, `readest-browser`, that has to be next to the app and is started only for this; the app itself has no browser in it. Its cookies are kept apart from those of your browser.

On Android, a page that is shared with the app from a browser becomes a book with its article.

Books mailed to your own Readest address, or sent by its browser extension, are taken in by one of your devices; which of them do so, the address and who may write to it are in Settings, Integrations, **Send to Readest**. The address is one of Readest's paid features.

Books go straight to other devices in your network, too, and come from them, once you say yes to it: **Nearby BookDrop**, which Readest and [LocalSend](https://localsend.org) understand. Choose *Send to Nearby Device* in a book's menu, or *Nearby* with several selected. As in Readest it is on by default, so others in the network see this device by its name while the app is in front; turn that off, or choose the name, in Settings, Integrations. A device that you tick *Always accept from* for isn't asked about any more; as in Readest, that is one of the paid features.

## Languages

The app speaks 34 languages, as Readest does and in its words: the system's, or the one chosen in Settings, Language. What only this app has, as its mods, is in English. `core/data/languages/make.py` takes the words from Readest's sources. Arabic, Hebrew and Persian are written from right to left, but the screens aren't mirrored for them.

## Folders

**From Folder** takes in the books of a folder, by format and size, with its folders as groups if you want. They can be read where they are, without a copy: then deleting a book from the library leaves its file alone. **From Image Folder** makes one comic of the pictures in a folder, on computers; **Reconnect Folder** there makes one you have again, from where its pictures are now, with its place and notes kept. Folders can be watched for new books, which are looked for when the app starts and when it comes back to the front.

## Series, and what others see

A series can be kept on the device ahead of where you are in it: the next books of it are fetched as you go on, as many as you choose, and the files of those you finished can be removed with a button. On the last page of a book the next one of its series is offered, and one more turn of the page opens it.

On computers, **Settings, Integrations, Discord** shows the title and author of the open book on your Discord profile. It is off until you turn it on.

## Mods

Settings, Mods has what Readest doesn't: all of it is off until you turn it on, and it stays on the device (`mods.json` beside the library).

- Interface Size: menus, dialogs, the sidebar and the library from 70 to 160 %. The text of books keeps its size.
- Features: turn off what you don't use, from Read Aloud to Statistics; its buttons, menu lines, shortcuts and settings go away, and without page thumbnails none are drawn. The sidebar can stay away from books that have no contents. “Invert Image In Dark Mode” can be put beside “Apply Theme Colors”, in the open book's menu.
- Contents: the list in the sidebar as Readest's, as Chrome's or Firefox's beside a PDF, by their own stylesheets, or, unless you choose one of these, as the theme itself has such lists: Apple's with Liquid Glass (on a phone a solid sheet, with its buttons and tabs of glass over it), Google's segmented list with Material 3 Expressive; with lines for each level and between entries, and its text from 70 to 160 %.
- Compact Bottom Bar: on a phone the buttons under the page stand closer together, and with Liquid Glass or Material the bar is no wider than they are.
- Clean Read Aloud: page numbers, the headers and footers that come again on each page, the small numbers of notes, those in brackets like [12] and the footnotes aren't read, each as you choose, and a sentence that goes over to the next page is read whole. A PDF doesn't say what is what: it is told by where a line stands, how large it is, and what the four pages before and after have in the same place. In EPUBs it goes by what the book says of its parts, and finds the page numbers and headers that were left between paragraphs.
- Read Aloud's player as the book's cover: it floats in the page's corner and goes to its place in the bar when that comes, with a ring around it for the chapter. It can float in the middle of the left or right edge instead. Tap it for the whole player, pull it left or right for a sentence, keep it there for a paragraph, hold it (or use the right button) for the button that ends it, or swipe up to that. The player can have such a button, too.
- Zoom Toward the Center: two fingers, or Ctrl and the wheel, keep the middle of the window where it is, and not what is under them.
- Snap to 100%: a zoom stops at 100% on its way past it, with a tick on phones, and goes on once the fingers go a little further.
- Quick Pinch to 100%: two fingers that quickly make the page smaller than 100% bring it back to that, as in Goodreads.
- Material 3 Expressive: the look of Android's own apps, in the color of the wallpaper, of the open book's cover, or of the theme's page, and in one of Android's styles (Tonal, Vibrant, Expressive, Neutral). Colors are made by Material's own library (its schemes of 2025), and sizes, shapes and springs are those of Compose: buttons get squarer while they are pressed, choices are connected buttons, switches have a sign on them, work on its way is a wave, and waiting is a shape that turns into others. What is at a page's foot is a toolbar that floats. The library has a large search bar, rounder covers, a card for each line of a list, and a button over the books to import more. Icons are Google's Material Symbols. It and glass take turns.
- Liquid Glass, used as Apple's guidelines say: what one does things with is glass that bends, blurs and lights what is behind it, and what one reads isn't, nor does glass lie on glass. Bars are groups of buttons that float over the page and the books, which fade out under them; on a phone the library's search field is at the bottom and its name is large until that scrolls away. The knobs of switches and sliders and the mark of a tab turn to glass only while they move, sheets and the sidebar float a little in from the edges, and buttons are round. There is a switch for each of these, and how tinted and how blurred it is can be set. Icons are Ionicons, as Apple's own may only be used on its systems. The optics are Morphe's for YouTube (GPL-3.0, `licenses/MORPHE-NOTICE.txt`). On Windows and Macs it only lets through what is behind it.
- Both go by what the system is told about contrast and transparency (Android, Mac, Windows and GNOME).
- Animations Redux: menus grow out of what was pressed, dialogs, panels, tabs and switches move on springs that can be turned back halfway; books fly to their places when the shelf is sorted, narrowed down or resized, and a cover grows into its book, which goes back into it. A page fades over into “Apply Theme Colors” and “Invert Image In Dark Mode”, and glides to its new size beside the sidebar when that is pinned. Pages that a setting leads to push their way in, and back. With Extended Animations the whole window goes over into a new theme, size or mod, and the page into any other look. What Read Aloud marks glides on to the next words, in any style, and its player answers each button. Nothing waits for it, and nothing moves if the system is set to reduce motion, or on E-Ink.

## Compatibility with Readest

Books have the hashes Readest gives them, page numbers count as Readest's do, and places are the EPUB CFIs foliate-js writes: `core/tests/data/alice-cfis.mjs` makes 325 of them with Readest's own code, and the tests compare. The library is a folder of its own (`readest-native` in the system's app data folder); Readest's isn't touched.

## Not there yet

- Syncing with iCloud, which only Apple's own systems have
- Scripts in books
- Readest's experimental way for the AI to search a book (Reedy)

## For developers

`READEST_NATIVE_TIMES=1` prints how long the shelf and each page took to be drawn; `READEST_NATIVE_HOME` moves the library. With `--features profiler`, `READEST_NATIVE_DRIVE=FILE` does what the lines of a file say and prints how long each held the window up; `desktop/sweep` has such files, and `home.py`, which makes a library of 3,000 books for them. `cargo run -p readest-core --example screen -- BOOK OUT.png` paints a screen of a book to a file.

What keeps frames short, on a phone most of all. `READEST_NATIVE_FRAMES=1` with the profiler lists each one:

- Only what changes is drawn. What stays under something that moves is kept as a picture: `ui::kept` for the screens between which a book opens, and the renderer by itself for what is behind glass, told by the bytes it is drawn from.
- What only goes its way isn't drawn anew for that: `Window::with_moving` asks where it is for each frame, and moves its picture. A frame that anything else asks for is drawn as a whole, so nothing behind it should change meanwhile: colors that fade are at their end at once, and a shade over the window goes over the glass's picture of what is behind it.
- What is on glass goes into the same pass as the glass. On a phone each pass takes the whole screen from memory and back. So all glass that doesn't lie on other glass is drawn at once (`Scene::order_of_glass`), and what moves behind it isn't put aside first: only the strips that are seen through it are drawn ahead, half as large, as they are blurred anyway.
- Glass that stands still, with nothing new behind it, is drawn once and kept (`Layer::done`): scrolling on a sheet of glass costs what it does without. Well inside of it nothing bends, and the shader leaves that out (`inside`). While nothing moves nothing is drawn.
- What is large is made before a lock is taken, not under it: who draws needs the atlas for each letter.
- A phone takes a moment to change its screen's rate, which is as long as a menu takes to go: it stays at the highest while there is more to be seen than a page.
- What is ready in the middle of an animation waits until that is over, if it takes longer than a frame.

AGPL-3.0, as Readest. The fonts are under the Open Font License and, Roboto Slab, the Apache License (`core/fonts/OFL.txt`), the background pictures are Readest's, the Chinese dictionaries (`core/data/chinese.gz`) OpenCC's under the Apache License 2.0, the icons under the licenses in `desktop/assets/icons/README.md`, the glass is from Morphe under the GPL-3.0 with the terms in `licenses/MORPHE-NOTICE.txt`.
