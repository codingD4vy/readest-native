//! What draws the windows on Windows: the renderer that Linux and Android have, over Direct3D 12. GPUI's own for Windows knows
//! nothing of glass, of leaves that turn, or of pictures that other threads send ahead (`patches/gpui_renderer_wgpu.diff`).
//! The names are those of the crate it takes the place of.
#![cfg(windows)]

use anyhow::{Context, Result};
use gpui::{DevicePixels, GpuSpecs, PlatformAtlas, Scene, Size, WindowBackgroundAppearance};
use gpui_renderer_wgpu::{GpuContext, WgpuRenderer, WgpuSurfaceConfig, wgpu};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use std::{num::NonZeroIsize, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};
use windows::Win32::{Foundation::{HWND, RECT}, UI::WindowsAndMessaging::GetClientRect};

/// How Windows wants letters to be drawn.
#[derive(Clone, Copy)]
pub struct FontRenderingParams {
    pub gamma_ratios: [f32; 4],
    pub grayscale_enhanced_contrast: f32,
    pub subpixel_enhanced_contrast: f32,
    pub is_bgr: bool,
}

#[derive(Clone, Copy, Debug)]
struct Handle(NonZeroIsize);

impl HasWindowHandle for Handle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the platform drops a window's renderer before the window.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

impl HasDisplayHandle for Handle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

struct Shared {
    /// Only used on the thread of the windows.
    gpu: GpuContext,
    /// A window found the graphics card gone.
    lost: AtomicBool,
}

// SAFETY: the thread that waits for the screen has this only to look at `lost`, and to hand it back to that of the windows, which
// waits for nothing else meanwhile.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

/// What all windows share.
#[derive(Clone)]
pub struct D3D11Session(Arc<Shared>);

impl D3D11Session {
    pub fn new(_: bool) -> Result<Self> {
        Ok(Self(Arc::new(Shared { gpu: GpuContext::default(), lost: AtomicBool::new(false) })))
    }

    pub fn uses_direct_composition(&self) -> bool {
        false
    }

    pub fn create_renderer(&self, hwnd: HWND, text: FontRenderingParams) -> Result<D3D11Renderer> {
        let since = Instant::now();
        wgpu_hal::dx12::SHADERS.get_or_init(|| wgpu_hal::dx12::KeptShaders {
            // What a start on Windows left in that folder, one after another. After a change to the shaders, theirs are compiled at the
            // first start until this is renewed.
            shipped: include_bytes!("../shaders.bin"),
            folder: std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, Into::into).join("readest-native").join("shaders"),
        });
        let window = Handle(NonZeroIsize::new(hwnd.0 as isize).context("a window without a handle")?);
        let mut room = RECT::default();
        // SAFETY: the window is being made, and there.
        unsafe { GetClientRect(hwnd, &mut room) }?;
        let size = Size { width: DevicePixels((room.right - room.left).max(1)), height: DevicePixels((room.bottom - room.top).max(1)) };
        // The platform asks for a frame each time the screen shows one: that isn't waited for once more.
        let config = WgpuSurfaceConfig { size, transparent: false, preferred_present_mode: Some(wgpu::PresentMode::Mailbox) };
        let renderer = WgpuRenderer::new(self.0.gpu.clone(), &window, config, None).context("Starting the graphics card")?;
        let mut this = D3D11Renderer { renderer, window, text, shared: self.0.clone(), waits: false };
        this.set_text();
        if std::env::var_os("READEST_NATIVE_TIMES").is_some() {
            let on = this.renderer.gpu_specs().map(|s| format!("{} ({})", s.device_name, s.driver_info)).unwrap_or_default();
            eprintln!("a window's renderer took {} ms, on {on}", since.elapsed().as_millis());
        }
        Ok(this)
    }

    pub fn recover_renderer(&self, renderer: &mut D3D11Renderer) -> Result<()> {
        renderer.waits = true;
        renderer.renderer.recover(&renderer.window)?;
        renderer.set_text();
        Ok(())
    }

    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn device_monitor(&self, on_recovered: impl Fn(&Self) + Send + 'static) -> impl FnMut() -> Result<()> + Send + 'static {
        let session = self.clone();
        move || {
            if session.0.lost.swap(false, Ordering::Acquire) {
                // One that comes back at once may show nothing.
                std::thread::sleep(Duration::from_millis(350));
                on_recovered(&session);
            }
            Ok(())
        }
    }
}

pub struct D3D11Renderer {
    renderer: WgpuRenderer,
    window: Handle,
    text: FontRenderingParams,
    shared: Arc<Shared>,
    /// Until there is a scene for the new graphics card.
    waits: bool,
}

impl D3D11Renderer {
    fn set_text(&mut self) {
        let t = self.text;
        self.renderer.set_subpixel_layout(t.is_bgr);
        self.renderer.set_text(t.gamma_ratios, t.grayscale_enhanced_contrast, t.subpixel_enhanced_contrast);
    }

    pub fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.renderer.sprite_atlas().clone()
    }

    pub fn draw(&mut self, scene: &Scene, _: WindowBackgroundAppearance) -> Result<()> {
        if self.waits {
            return Ok(());
        }
        if self.renderer.device_lost() {
            self.waits = true;
            self.shared.lost.store(true, Ordering::Release);
            return Ok(());
        }
        // The first time it may only have found out that the window has another size.
        if !self.renderer.draw(scene) {
            self.renderer.draw(scene);
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    pub fn render_to_image(&mut self, _: &Scene, _: WindowBackgroundAppearance) -> Result<image::RgbaImage> {
        anyhow::bail!("not here")
    }

    pub fn resize(&mut self, size: Size<DevicePixels>) {
        self.renderer.update_drawable_size(Size { width: size.width.max(DevicePixels(1)), height: size.height.max(DevicePixels(1)) });
    }

    pub fn gpu_specs(&self) -> Result<GpuSpecs> {
        self.renderer.gpu_specs().context("no graphics card")
    }

    pub fn mark_drawable(&mut self) {
        self.waits = false;
    }
}
