#![cfg(target_os = "macos")]

use gpui::{
    Bounds, ContentMask, DevicePixels, Glass, PaintSurface, Quad, ScaledPixels, Scene, point, rgb,
    size,
};
use gpui_platform_apple::metal_renderer::MetalRenderer;

#[test]
fn glass_samples_the_scene_behind_it() {
    let mut renderer = MetalRenderer::new_headless(Default::default()).unwrap();
    let mut render = |shift, frost, tint, width| {
        let mut scene = Scene::default();
        let rect = |x, y, w, h| {
            Bounds::new(
                point(ScaledPixels(x), ScaledPixels(y)),
                size(ScaledPixels(w), ScaledPixels(h)),
            )
        };
        let bounds = rect(0., 0., width as f32, 96.);
        let mask = ContentMask { bounds };
        let quad = |bounds, color| Quad {
            bounds,
            content_mask: mask,
            background: rgb(color).into(),
            ..Default::default()
        };
        for x in (0..width).step_by(4) {
            scene.insert_primitive(quad(
                rect(x as f32, 0., 4., 96.),
                if x % 8 == 0 { 0xffffff } else { 0 },
            ));
        }
        // A headless render has no AppKit hierarchy. Even if True Liquid Glass is
        // preferred, clipped panels must still be drawn by the Morphe shader.
        let glass = Glass {
            system: 1.,
            shape: [16., 16., 128., 64.],
            radii: [16.; 2],
            density: 1.,
            alpha: 1.,
            saturation: 1.,
            band: 16.,
            shift,
            frost,
            tint: [1., 0., 0., tint],
            ..Default::default()
        };
        scene.insert_primitive(PaintSurface {
            order: 0,
            bounds,
            content_mask: ContentMask {
                bounds: rect(0., 0., 130., 96.),
            },
            glass: Some(glass),
            leaf: None,
            image_buffer: None,
        });
        scene.insert_primitive(quad(rect(40., 40., 12., 12.), 0x00ff00));
        scene.finish();
        renderer
            .render_scene_to_image(&scene, size(DevicePixels(width), DevicePixels(96)))
            .unwrap()
    };
    let flat = render(0., 0., 0., 160);
    let clear = render(18., 0., 0., 160);
    let blurred = render(18., 8., 0., 160);
    let tinted = render(18., 8., 0.7, 176);
    assert!((17..30).any(|x| flat[(x, 48)][0].abs_diff(clear[(x, 48)][0]) > 70));
    let contrast = |im: &image::RgbaImage| im[(81, 48)][0].abs_diff(im[(85, 48)][0]);
    assert!(contrast(&clear) > 180 && contrast(&blurred) < 40);
    assert!(tinted[(81, 48)][0] > tinted[(81, 48)][1] + 100);
    assert_eq!(tinted[(45, 45)].0, [0, 255, 0, 255]);
    assert_eq!(tinted[(134, 48)].0, [0, 0, 0, 255]);
}

#[test]
fn overlapping_layers_see_earlier_glass_and_disappear_when_disabled() {
    let mut renderer = MetalRenderer::new_headless(Default::default()).unwrap();
    let px = ScaledPixels;
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(192.), px(96.)));
    let content_mask = ContentMask { bounds };
    let paint = |x, width, tint, frost| PaintSurface {
        order: 0,
        bounds,
        content_mask,
        image_buffer: None,
        leaf: None,
        glass: Some(Glass {
            shape: [x, 8., width, 80.],
            density: 1.,
            alpha: 1.,
            saturation: 1.,
            tint,
            frost,
            band: 12.,
            ..Default::default()
        }),
    };
    let mut scene = Scene::default();
    scene.insert_primitive(Quad {
        bounds,
        content_mask,
        background: rgb(0x000000).into(),
        ..Default::default()
    });
    let mut plain = Scene::default();
    plain.insert_primitive(Quad {
        bounds,
        content_mask,
        background: rgb(0x000000).into(),
        ..Default::default()
    });
    // Two separate panels form one batch, followed by two overlapping panels.
    scene.insert_primitive(paint(4., 80., [1., 0., 0., 1.], 0.));
    scene.insert_primitive(paint(108., 80., [0., 1., 0., 1.], 0.));
    scene.insert_primitive(paint(10., 172., [0., 0., 1., 0.5], 12.));
    scene.insert_primitive(paint(62., 68., [1., 1., 1., 0.8], 0.));
    scene.finish();
    plain.finish();
    let size = size(DevicePixels(192), DevicePixels(96));
    let image = renderer.render_scene_to_image(&scene, size).unwrap();
    let [r, g, b, _] = image[(38, 48)].0;
    assert!(r > 95 && g < 40 && b > 95, "left {:?}", [r, g, b]);
    let [r, g, b, _] = image[(154, 48)].0;
    assert!(r < 40 && g > 95 && b > 95, "right {:?}", [r, g, b]);
    assert!(image[(96, 48)].0[..3].iter().all(|c| *c > 190));
    let off = renderer.render_scene_to_image(&plain, size).unwrap();
    assert_eq!(off[(96, 48)].0, [0, 0, 0, 255]);
}
