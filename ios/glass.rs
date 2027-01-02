//! Insert UIKit materials between GPUI's normal draw passes. Only the host
//! window participates. Offscreen pages and transitions stay self-contained.
use super::*;
use std::ffi::c_void;

unsafe extern "C" {
    fn readest_glass_layer(index: usize) -> *mut c_void;
    fn readest_glass_panel(index: usize, item: usize, values: *const f32);
    fn readest_glass_finish(count: usize);
}

// Bound the drawable pool even for documents with many overlapping popups.
const LIMIT: usize = 2;

pub(super) struct Host {
    instance: wgpu::Instance,
    surfaces: Vec<(wgpu::Surface<'static>, Size<DevicePixels>)>,
    frames: Vec<wgpu::SurfaceTexture>,
}

pub(super) struct Plane {
    pub view: wgpu::TextureView,
    pub batches: Vec<PrimitiveBatch>,
    pub begin: (u32, usize),
}

impl Host {
    pub fn new(instance: wgpu::Instance) -> Self {
        Self {
            instance,
            surfaces: Vec::new(),
            frames: Vec::new(),
        }
    }

    fn acquire(
        &mut self,
        index: usize,
        config: &wgpu::SurfaceConfiguration,
        device: &wgpu::Device,
        size: Size<DevicePixels>,
    ) -> Option<wgpu::TextureView> {
        // The main-thread UIKit host retains both metal layers for its lifetime.
        let layer = unsafe { readest_glass_layer(index) };
        if layer.is_null() {
            return None;
        }
        if self.surfaces.len() == index {
            let surface = unsafe {
                self.instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer))
            }
            .ok()?;
            self.surfaces.push((
                surface,
                Size {
                    width: DevicePixels(0),
                    height: DevicePixels(0),
                },
            ));
        }
        let (surface, current) = &mut self.surfaces[index];
        if *current != size {
            let mut config = config.clone();
            config.width = size.width.0 as u32;
            config.height = size.height.0 as u32;
            config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
            surface.configure(device, &config);
            *current = size;
        }
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            _ => {
                current.width = DevicePixels(0);
                return None;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.frames.push(frame);
        Some(view)
    }

    pub fn split(
        &mut self,
        scene: &Scene,
        batches: &mut Vec<PrimitiveBatch>,
        config: &wgpu::SurfaceConfiguration,
        device: &wgpu::Device,
        size: Size<DevicePixels>,
    ) -> Vec<Plane> {
        if scene.over.is_some() {
            return Vec::new();
        }
        // Departing menus can still be in the scene at zero opacity. Do not
        // spend one of the two UIKit planes on an invisible batch.
        batches.retain(|batch| match batch {
            PrimitiveBatch::Surfaces(range) => scene.surfaces[range.clone()]
                .iter().any(|s| s.glass.is_none_or(|g| g.alpha > 0.)),
            _ => true,
        });
        // A shader lens must still sample everything below it. Never split below
        // an effect that needs the original canvas.
        let mut cuts = Vec::new();
        for (i, batch) in batches.iter().enumerate().rev() {
            let PrimitiveBatch::Surfaces(range) = batch else {
                continue;
            };
            let group = &scene.surfaces[range.clone()];
            if !group.iter().any(|s| s.glass.is_some()) {
                continue;
            }
            if group.iter().any(|s| {
                s.glass.is_none_or(|g| {
                    // UIVisualEffectView requires opaque ancestors. Let Morphe
                    // composite fractional opacity, including the backdrop it samples.
                    g.system == 0.
                        || (g.alpha > 0. && g.alpha < 1.)
                        || g.shape[2] <= 0.
                        || g.shape[3] <= 0.
                        || g.bubble_alpha > 0.
                        || g.touch_lens[2] > 0.
                        || g.radii[0] != g.radii[1] && g.radii[0].min(g.radii[1]) > 0.
                })
            }) {
                break;
            }
            cuts.push((i, range.clone()));
            if cuts.len() == LIMIT {
                break;
            }
        }
        // Acquire everything before changing the normal scene so a missing
        // drawable just gives one complete frame of Morphe.
        let mut planes = Vec::new();
        for (index, (cut, range)) in cuts.iter().rev().enumerate() {
            let Some(view) = self.acquire(index, config, device, size) else {
                self.frames.clear();
                return Vec::new();
            };
            let mut begin = (0u32, 0usize);
            for batch in &batches[..*cut] {
                match batch {
                    PrimitiveBatch::Quads(r) => begin.0 += r.len() as u32,
                    PrimitiveBatch::Paths(r) => {
                        begin.1 += scene.paths[r.clone()]
                            .iter()
                            .map(PaintedPath::tile_count)
                            .sum::<usize>()
                    }
                    _ => {}
                }
            }
            for (item, surface) in scene.surfaces[range.clone()].iter().enumerate() {
                let g = surface.glass.expect("eligible glass");
                let [x, y, w, h] = g.shape;
                // The effect casts a shadow outside the rounded shape. GPUI
                // already padded the surface and supplied the ancestor clip.
                let clip = surface.bounds.intersect(&surface.content_mask.bounds);
                let values = [
                    x,
                    y,
                    w,
                    h,
                    g.radii[0],
                    g.radii[1],
                    g.alpha,
                    g.dark,
                    clip.left().0,
                    clip.top().0,
                    clip.right().0,
                    clip.bottom().0,
                ];
                unsafe { readest_glass_panel(index, item, values.as_ptr()) };
            }
            planes.push(Plane {
                view,
                begin,
                batches: Vec::new(),
            });
        }
        for ((cut, _), plane) in cuts.into_iter().zip(planes.iter_mut().rev()) {
            plane.batches = batches.split_off(cut + 1);
            batches.pop();
        }
        planes
    }

    pub fn finish(&mut self, queue: &wgpu::Queue, success: bool) {
        if !success {
            self.frames.clear()
        }
        let count = self.frames.len();
        for frame in self.frames.drain(..) {
            queue.present(frame);
        }
        unsafe { readest_glass_finish(count) };
    }
}
