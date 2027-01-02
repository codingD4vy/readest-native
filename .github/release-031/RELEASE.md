# Readest Native 0.3.1

## Now on iPhone and iPad

The first iOS release runs on iPhone and iPad with iOS or iPadOS 16 or later. Use the unsigned IPA with your signing tool, or add the [Readest Native source](https://github.com/codingD4vy/readest-native/releases/latest/download/sidestore.json) to SideStore.

On macOS 26, iOS 26 and iPadOS 26, **True Liquid Glass** uses Apple’s material on supported menus and controls. Other surfaces use Morphe glass. You can turn off the system effect in **Settings → Mods → Glass**.

## Find your place

- Turn on **Bookmarks on the Scrubber** to see where you left bookmarks. Drag near a marker to snap to it and preview the passage.
- Enable **Pan and Zoom in Books** to magnify an EPUB or a reflowed PDF without changing the font size. Pinch or Ctrl-scroll, then drag to move around the page.
- Choose what the header and footer do when the reading controls appear. Keep the chapter title centered, move it into the toolbar or let it fade away.

## Read Aloud

- **Double Tap to Read Aloud** starts or moves playback to a word. Voices without word timing start at the sentence. This option replaces double-tap selection when enabled.
- Adjust the pause between paragraphs. Seeking within audio already prepared by the player reuses it.
- The sleep timer can bookmark where you started and where playback stopped. **Fade Out** gradually lowers the volume during the last third of the timer, up to 15 minutes, or near the end of the chapter.

## PDF reflow

- High Accuracy keeps more proofs, glossary entries, captions and numbered lists in reading order. It handles more cases where formulas interrupt sentences or where a diagram sits beside its labels.
- The progress bar shows gaps in saved reflow pages. Dragging over a gap waits until you release the slider before preparing that page.
- The PDF reader prepares nearby pages in the direction you turn and releases distant page images after long jumps.

Reflow still works best with selectable text. High Accuracy reads the layout of a page. It cannot recover missing text from an image-only scan.

## Library and book details

- Turn on **Hide Empty Details in Book Detail View** under **Settings → Mods → Customization** to skip empty fields and sections. **Edit Metadata** still shows every field.
- **Search Within Group** limits a search to the open author, series or collection. The side buttons on a mouse now go back and forward through collections and restore your scroll position.
- Paste a DOI into **Identifier** and choose **Look up DOI** to review suggested metadata from Crossref and OpenAlex. The editor now previews formatted descriptions and supports undo and redo.
- Open a cloud book as soon as its reading position arrives. Notes appear as they finish syncing. Search spends less time matching ordinary Latin text in mixed-language books.
- **Animations Redux** adds feedback to library selection, settings, internal links and saved reflow controls.

## Bug fixes since 0.3.0

### Reading and Read Aloud

- Long chapter titles stay clear of toolbar buttons and the camera cutout. The **Go Back** button keeps its width as its label changes.
- The Read Aloud player stays above reader panels while they open and close. Long transcript lines stay visible, and the seek slider holds its position while playback catches up.

### PDFs

- Fixed cases where High Accuracy split a sentence around a formula, detached a diagram from its labels, or read across table columns.
- More footnote links open the whole note, including continuation lines and numbered items. Raised fractions are less likely to be mistaken for footnote references.
- Read Aloud skips more running headers and printed footnotes while keeping figure captions.
- Removed stray padding from PDF bookmark titles.

### Library and settings

- Carousel arrows stay visible when the pointer moves onto them.
- The selected Settings tab shows its label immediately. Material and Liquid Glass buttons keep their text color on hover.
- Fixed duplicate downloads when a server returns the entire book in response to a partial request.
- On macOS, the file picker opens on the active reader window.

## Downloads

Choose the APK for 64-bit ARM Android devices, the IPA for iPhone or iPad, the ARM64 ZIP for Apple silicon Macs, the x86-64 ZIP for Windows or the x86-64 tarball for Linux. Extract the complete desktop archive. Use SHA256SUMS.txt to verify your download.
