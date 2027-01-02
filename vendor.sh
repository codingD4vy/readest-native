#!/bin/sh
# Fetches Blitz, Stylo and Taffy at the versions Readest Lite pins and applies its patches (columns
# on the root, text rects, layout fixes), copied from apps/readest-lite/patches. Run it once
# before the first build: vendor/ is not committed. blitz-text, parley and blitz-vertical are this
# project's: hyphenation as Chrome does it, text widths rounded up, superscripts as high as in Chrome, and letters that stand
# upright on a page that lies on its side.
set -e
cd "$(dirname "$0")"; P=$PWD/patches; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
# A download that hangs begins anew.
curl() { command curl --connect-timeout 10 --speed-limit 1000 --speed-time 10 --retry 5 --retry-all-errors "$@"; }
# On Windows Git may change line endings, and then no patch fits.
at() { git init -q "$3"; git -C "$3" config core.autocrlf false; git -C "$3" config core.longpaths true; git -C "$3" fetch -q --depth 1 "$1" "$2"; git -C "$3" -c advice.detachedHead=false checkout -q FETCH_HEAD; }
at https://github.com/DioxusLabs/blitz f9d0e8c76a5fd9ca10d426ac2c065a4f2ecaecb3 "$T/blitz"
at https://github.com/servo/stylo 2dca34592ced37c6aa01733e94206a767194cf9d "$T/stylo"
at https://github.com/DioxusLabs/taffy fca167cf659b8bf48019d0dea90624109a78103f "$T/taffy"
rm -rf vendor; mkdir -p vendor/blitz/packages vendor/stylo vendor/taffy
for p in blitz-dom blitz-html blitz-paint blitz-traits stylo_taffy debug_timer; do cp -R "$T/blitz/packages/$p" vendor/blitz/packages/; done
cp "$T/blitz/Cargo.toml" "$T"/blitz/LICENSE* vendor/blitz/
for c in malloc_size_of selectors servo_arc style style_derive style_traits stylo_atoms stylo_dom stylo_static_prefs to_shmem to_shmem_derive; do cp -R "$T/stylo/$c" vendor/stylo/; done
cp "$T/stylo/Cargo.toml" vendor/stylo/
cp -R "$T/taffy/src" "$T/taffy/Cargo.toml" "$T/taffy/LICENSE" "$T/taffy/README.md" vendor/taffy/
# Parley as it is published, checked as Cargo would.
curl -sSfL https://static.crates.io/crates/parley/parley-0.12.0.crate -o "$T/parley.crate"
echo "61bd0c0c1737f0b3d3726dc06b225083af213b61913e4fbae1670613a106c6ce  $T/parley.crate" | sha256sum -c --quiet -
tar xzf "$T/parley.crate" -C "$T"; mkdir vendor/parley; cp -R "$T/parley-0.12.0/src" "$T/parley-0.12.0/Cargo.toml" "$T"/parley-0.12.0/LICENSE* vendor/parley/
# And GPUI: a space at the end of a line takes no room, as in CSS.
curl -sSfL https://static.crates.io/crates/gpui/gpui-0.3.0.crate -o "$T/gpui.crate"
echo "92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c  $T/gpui.crate" | sha256sum -c --quiet -
tar xzf "$T/gpui.crate" -C "$T"; mkdir vendor/gpui; for f in src resources Cargo.toml build.rs LICENSE-APACHE README.md; do cp -R "$T/gpui-0.3.0/$f" vendor/gpui/; done
# Apple's Metal renderer uses the same glass shader as the other desktops.
curl -sSfL https://static.crates.io/crates/gpui_platform_apple/gpui_platform_apple-0.3.0.crate -o "$T/apple.crate"
echo "40c66e5c761edd470af0006b280667165bc660767e4baf1f426eed6315ee7c52  $T/apple.crate" | sha256sum -c --quiet -
tar xzf "$T/apple.crate" -C "$T"; mkdir vendor/gpui_platform_apple; for f in src Cargo.toml build.rs LICENSE-APACHE; do cp -R "$T/gpui_platform_apple-0.3.0/$f" vendor/gpui_platform_apple/; done
# Attach open dialogs to their Mac window, including windows pinned above others.
curl -sSfL https://static.crates.io/crates/gpui_platform_macos/gpui_platform_macos-0.3.0.crate -o "$T/mac.crate"
echo "c824aeadb7d718d6407c7cb61912844a89e948085419446b641af737657d3afd  $T/mac.crate" | sha256sum -c --quiet -
tar xzf "$T/mac.crate" -C "$T"; mkdir vendor/gpui_platform_macos; for f in src Cargo.toml LICENSE-APACHE; do cp -R "$T/gpui_platform_macos-0.3.0/$f" vendor/gpui_platform_macos/; done
# What draws on Android: it kept the keys for volume and media from the system, and opened no links.
at https://github.com/itsbalamurali/gpui-mobile a6d4262a4d2b5cb75faf609b9e325e4df08f78c4 "$T/mobile"
mkdir vendor/gpui-mobile; for f in src Cargo.toml README.md LICENSE-AGPL; do cp -R "$T/mobile/$f" vendor/gpui-mobile/; done
# What paints PDFs under Hayro: a chart clips each of its marks to the same rectangle, worked out anew every time.
curl -sSfL https://static.crates.io/crates/vello_common/vello_common-0.4.0.crate -o "$T/vello.crate"
echo "6d9447018538224861c1bd825471dcc67ffa973c97de666bf6296b72dbb2f166  $T/vello.crate" | sha256sum -c --quiet -
tar xzf "$T/vello.crate" -C "$T"; mkdir vendor/vello_common; for f in src Cargo.toml README.md LICENSE-APACHE LICENSE-MIT; do cp -R "$T/vello_common-0.4.0/$f" vendor/vello_common/; done
# What shapes the text of the screens: it read every font file there is for each weight of a font that was new.
curl -sSfL https://static.crates.io/crates/cosmic-text/cosmic-text-0.19.0.crate -o "$T/cosmic.crate"
echo "be17b688510d934ce13f48a2beba700e11583e281e0fda99c22bb256a14eda73  $T/cosmic.crate" | sha256sum -c --quiet -
tar xzf "$T/cosmic.crate" -C "$T"; mkdir vendor/cosmic-text; for f in src Cargo.toml README.md LICENSE-APACHE LICENSE-MIT; do cp -R "$T/cosmic-text-0.19.0/$f" vendor/cosmic-text/; done
# What draws all that: pictures can go to the GPU from other threads.
curl -sSfL https://static.crates.io/crates/gpui_renderer_wgpu/gpui_renderer_wgpu-0.3.0.crate -o "$T/wgpu.crate"
echo "4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60  $T/wgpu.crate" | sha256sum -c --quiet -
tar xzf "$T/wgpu.crate" -C "$T"; mkdir vendor/gpui_renderer_wgpu; for f in src Cargo.toml LICENSE-APACHE; do cp -R "$T/gpui_renderer_wgpu-0.3.0/$f" vendor/gpui_renderer_wgpu/; done
# What reads a PDF's pages for Hayro: a page that nobody wants any more is given up, and a scan is decoded once for all parts of it.
curl -sSfL https://static.crates.io/crates/hayro-interpret/hayro-interpret-0.10.0.crate -o "$T/hayro.crate"
echo "dfbe7770c59913e595be4ac3b3b05b1330d3dd9a36506f79aa38f6d42bf87d5b  $T/hayro.crate" | sha256sum -c --quiet -
tar xzf "$T/hayro.crate" -C "$T"; mkdir vendor/hayro-interpret; for f in src assets Cargo.toml README.md LICENSE-APACHE LICENSE-MIT; do cp -R "$T/hayro-interpret-0.10.0/$f" vendor/hayro-interpret/; done
# Preserve explicitly named small capitals when extracting PDF text.
curl -sSfL https://static.crates.io/crates/hayro-font/hayro-font-0.6.0.crate -o "$T/font.crate"
echo "7280853684e279fa21a972f6d7da39df7a4833a055c27fa5af95412b721a6c08  $T/font.crate" | sha256sum -c --quiet -
tar xzf "$T/font.crate" -C "$T"; mkdir vendor/hayro-font; for f in src assets Cargo.toml README.md LICENSE-APACHE LICENSE-MIT; do cp -R "$T/hayro-font-0.6.0/$f" vendor/hayro-font/; done
# What speaks to the graphics card: on Windows it had each shader compiled at every start, and started every card there is.
curl -sSfL https://static.crates.io/crates/wgpu-hal/wgpu-hal-31.0.1.crate -o "$T/hal.crate"
echo "97ba5a341557bbb85a670e1f710ea500d069013d4add5b23eea7548a3755e2db  $T/hal.crate" | sha256sum -c --quiet -
tar xzf "$T/hal.crate" -C "$T"; mkdir vendor/wgpu-hal; for f in src Cargo.toml build.rs README.md LICENSE.APACHE LICENSE.MIT; do cp -R "$T/wgpu-hal-31.0.1/$f" vendor/wgpu-hal/; done
for t in ${PATCHES:-blitz stylo taffy blitz-text parley gpui gpui-controls gpui_platform_apple gpui_platform_macos gpui-mobile vello_common cosmic-text gpui_renderer_wgpu blitz-vertical hayro-interpret hayro-font wgpu-hal gpui-ios-glass}; do (cd vendor && patch -p0 -s < "$P/$t.diff"); done
