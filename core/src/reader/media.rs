//! A picture or a table seen by itself, larger: what Readest's image and table viewers show.

use super::*;
use crate::sheet;
use blitz_dom::NodeId;

/// What of a book is looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// What is at a point of the page.
    At(f32, f32),
    /// The picture before or after the one that is seen.
    By(isize),
    /// The picture at a point, to copy or to save.
    File(f32, f32),
}

pub struct Picture<P> {
    pub picture: P,
    /// Its own size, in px.
    pub size: (u32, u32),
    /// The file it is of, and its name's end.
    pub file: Arc<Vec<u8>>,
    pub kind: &'static str,
    pub caption: String,
    /// Which it is of those in the chapter.
    pub at: usize,
    pub of: usize,
}

pub struct Table<P> {
    pub parts: Vec<P>,
    pub size: (f32, f32),
}

/// What kind of file these bytes are of.
fn kind(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::Gif) => "gif",
        Ok(image::ImageFormat::WebP) => "webp",
        Ok(_) => "png",
        Err(_) => "svg",
    }
}

impl<P: Clone> Reader<'_, P> {
    pub(super) fn look_at(&mut self, ask: Look) -> Result<()> {
        let Doc::Epub(book) = &self.doc else { return Ok(()) };
        let book = book.clone();
        match ask {
            Look::By(by) => {
                let Some((section, node)) = self.looked_at else { return Ok(()) };
                let all = self.section(section)?.pictures();
                let to = all.iter().position(|n| *n == node).and_then(|i| i.checked_add_signed(by)).and_then(|i| all.get(i)).copied();
                let Some(node) = to else { return Ok(()) };
                self.show_picture(&book, section, node)?;
                self.go_to_place(section, Some(Place { node, offset: 0 }))?;
                self.moved()
            }
            Look::File(x, y) => {
                let Some(((i, tile), across, down)) = self.tile_at(x, y)? else { return Ok(()) };
                let section = self.section(i)?;
                let Some((node, false)) = section.medium_at(tile, across, down) else { return Ok(()) };
                let Some(path) = section.picture_path(node) else { return Ok(()) };
                let file = book.read(&path)?;
                (self.tell)(Tell::PictureFile { kind: kind(&file), file: Arc::new(file), at: (x, y) });
                Ok(())
            }
            Look::At(x, y) => {
                let Some(((i, tile), across, down)) = self.tile_at(x, y)? else { return Ok(()) };
                match self.section(i)?.medium_at(tile, across, down) {
                    Some((node, false)) => self.show_picture(&book, i, node),
                    Some((node, true)) => self.show_table(&book, i, node),
                    None => Ok(()),
                }
            }
        }
    }

    pub(super) fn show_picture(&mut self, book: &Arc<Book>, i: usize, node: NodeId) -> Result<()> {
        let style = self.style.clone();
        let section = self.section(i)?;
        let all = section.pictures();
        let Some(path) = section.picture_path(node) else { return Ok(()) };
        let caption = section.caption(node);
        let file = book.read(&path)?;
        let kind = kind(&file);
        let as_shown = section.picture(node, &file, &style);
        let mut drawn = None;
        let image = match as_shown {
            Some(image) => image,
            // It is drawn, so it is drawn large.
            None => {
                let (dark, fonts, files) = (self.style.dark, self.fonts.clone(), book.clone());
                let files: sheet::Files = Arc::new(move |p| files.read(p).ok());
                let name = path.rsplit('/').next().unwrap_or(&path).replace('"', "&quot;");
                let html = format!("<style>html,body{{margin:0;background:transparent}} img{{display:block}}</style><img src=\"{name}\">");
                // First how large it means to be, and then that, as fine as it may be looked at.
                let wide = sheet::sheet_of(&path, &html, sheet::PART, 0.1, dark, &fonts, files.clone()).fit.clamp(1.0, sheet::PART);
                let mut it = sheet::sheet_of(&path, &html, wide, (2000.0 / wide).min(8.0), dark, &fonts, files);
                drawn = Some((wide.round() as u32, it.height.round() as u32));
                if it.parts.is_empty() {
                    return Ok(());
                }
                it.parts.swap_remove(0)
            }
        };
        self.looked_at = Some((i, node));
        let size = drawn.unwrap_or((image.width, image.height));
        let at = all.iter().position(|n| *n == node).unwrap_or(0);
        (self.tell)(Tell::Picture(Box::new(Picture { picture: (self.picture)(image), size, file: Arc::new(file), kind, caption, at, of: all.len() })));
        Ok(())
    }

    pub(super) fn show_table(&mut self, book: &Arc<Book>, i: usize, node: NodeId) -> Result<()> {
        let html = self.section(i)?.dom().0.get_node(node).map(|n| n.outer_html()).unwrap_or_default();
        let dark = self.style.dark;
        let (ink, line, head) = if dark { ("#ffffff", "#444444", "#2a2a2a") } else { ("#000000", "#cccccc", "#f5f5f5") };
        let width = (self.style.width - 48.0).max(200.0);
        let html = format!(
            "<style>html,body{{margin:0;background:transparent;color:{ink};font:16px/1.5 {}}} table{{border-collapse:collapse;border:1px solid {line}}}
            td,th{{border:1px solid {line};padding:8px 12px}} th{{background-color:{head};font-weight:600}} img{{max-width:100%;height:auto}} a{{color:inherit;text-decoration:none}}</style>{html}",
            style::family(&self.style.settings)
        );
        let (files, path, fonts) = (book.clone(), book.spine[i].path.clone(), self.fonts.clone());
        let files: sheet::Files = Arc::new(move |p| files.read(p).ok());
        // Twice as fine as the screen, for it can be brought nearer.
        let it = sheet::sheet_of(&path, &html, width, self.style.scale * 2.0, dark, &fonts, files);
        let size = (it.fit, it.height);
        (self.tell)(Tell::Table(Table { parts: it.parts.into_iter().map(self.picture).collect(), size }));
        Ok(())
    }
}
