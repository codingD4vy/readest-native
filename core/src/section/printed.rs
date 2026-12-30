use super::*;
use std::ops::Range;

/// Resample printed strokes once. When shrinking by two or more, widen the
/// filter so a thin line between sample points cannot disappear.
pub(super) fn resize(pixels: &[u8], (w, h): (u32, u32), (width, height): (u32, u32)) -> Option<Vec<u8>> {
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images::{Image, ImageRef}};
    // Bound the temporary allocation even at extreme font sizes and display scales.
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) || width * height > 2048 * 2048 { return None }
    let src = ImageRef::new(w, h, pixels, PixelType::U8x4).ok()?;
    let mut dst = Image::new(width, height, PixelType::U8x4);
    let algorithm = if w / width >= 2 || h / height >= 2 {
        ResizeAlg::Convolution(FilterType::Lanczos3)
    } else {
        ResizeAlg::Interpolation(FilterType::CatmullRom)
    };
    // Blitz already stores premultiplied BGRA.
    let options = ResizeOptions::new().resize_alg(algorithm).use_alpha(false);
    Resizer::new().resize(&src, &mut dst, &options).ok()?;
    Some(dst.into_vec())
}

#[test]
fn printed_strokes_survive_reduction_and_extreme_sizes_are_bounded() {
    let mut pixels = vec![255; 32 * 16 * 4];
    for row in pixels.chunks_exact_mut(32 * 4) {
        row[4..7].fill(0);
    }
    for (w, h) in [(8, 4), (25, 12), (48, 24)] {
        let out = resize(&pixels, (32, 16), (w, h)).unwrap();
        assert_eq!(out.len(), (w * h * 4) as usize);
        assert!(out.chunks_exact(w as usize * 4).all(|row| row.iter().any(|v| *v < 240)));
    }
    assert!(resize(&pixels, (32, 16), (u32::MAX, 30)).is_none());
    assert!(resize(&pixels, (32, 16), (0, 0)).is_none());
}

pub(super) struct Layer {
    pub(super) node: NodeId,
    picture: NodeId,
    words: Vec<(usize, usize, [f32; 4])>,
}
pub(super) fn layers(doc: &HtmlDocument) -> Vec<Layer> {
    let dom = Dom(doc);
    dom.inside(doc.root_element().id)
        .into_iter()
        .filter_map(|p| {
            let picture = doc.get_fragment_target(dom.attr(p, "data-region")?)?;
            let data = dom.attr(p, "data-words")?;
            if data.len() > 1 << 20 {
                return None;
            }
            let words: Vec<(usize, usize, [f32; 4])> = serde_json::from_str(data).ok()?;
            let (node, text) = dom.texts(p).into_iter().next()?;
            let mut end = 0;
            for &(at, n, [a, b, c, d]) in &words {
                if at < end
                    || n == 0
                    || !(0. <= a && a < c && c <= 1. && 0. <= b && b < d && d <= 1.)
                {
                    return None;
                }
                end = at.checked_add(n)?;
                text.get(at..end)?;
            }
            Some(Layer {
                node,
                picture,
                words,
            })
        })
        .collect()
}

impl Section {
    pub(super) fn ink_rects(&self, node: NodeId, range: Range<usize>) -> Option<Vec<Rect>> {
        let layer = self.printed.iter().find(|l| l.node == node)?;
        let r = self.doc.get_client_bounding_rect(layer.picture)?;
        Some(
            layer
                .words
                .iter()
                .filter_map(|&(from, len, [a, b, c, d])| {
                    (from < range.end && from + len > range.start).then(|| Rect {
                        x: r.x as f32 + a * r.width as f32,
                        y: r.y as f32 + b * r.height as f32,
                        width: (c - a) * r.width as f32,
                        height: (d - b) * r.height as f32,
                    })
                })
                .collect(),
        )
    }
    pub(super) fn printed_start(&self, node: NodeId, down: f32) -> Option<Place> {
        let layer = self.printed.iter().find(|l| l.node == node)?;
        let r = self.doc.get_client_bounding_rect(layer.picture)?;
        let word = layer.words.iter().find(|(_, _, b)| {
            if self.strip.is_some() {
                r.y as f32 + (b[1] + b[3]) * 0.5 * r.height as f32 > down
            } else {
                r.x as f32 + b[2] * r.width as f32 > 0.
            }
        })?;
        Some(Place {
            node,
            offset: word.0,
        })
    }
    pub(super) fn ink_hit(&self, tile: usize, x: f32, y: f32) -> Option<(Place, Place, Place)> {
        if self.printed.is_empty() {
            return None;
        }
        let (u, v) = self.inside(tile, x, y);
        let scroll = self.doc.viewport_scroll();
        let (x, y) = (u - scroll.x as f32, v - scroll.y as f32);
        for layer in &self.printed {
            let Some(r) = self.doc.get_client_bounding_rect(layer.picture) else {
                continue;
            };
            let (px, py) = (
                (x - r.x as f32) / r.width as f32,
                (y - r.y as f32) / r.height as f32,
            );
            if !(0.0..=1.).contains(&px) || !(0.0..=1.).contains(&py) {
                continue;
            }
            let place = |offset| Place {
                node: layer.node,
                offset,
            };
            if let Some(&(start, len, [left, _, right, _])) = layer
                .words
                .iter()
                .find(|(_, _, [a, b, c, d])| *a <= px && px <= *c && *b <= py && py <= *d)
            {
                let caret = if px > (left + right) * 0.5 + 1e-6 {
                    start + len
                } else {
                    start
                };
                return Some((place(start), place(start + len), place(caret)));
            }
        }
        None
    }
}
