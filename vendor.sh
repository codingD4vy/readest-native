#!/bin/sh
# Fetches Blitz, Stylo and Taffy at the versions Readest Lite pins and applies its patches (columns
# on the root, text rects, layout fixes), copied from apps/readest-lite/patches. Run it once
# before the first build: vendor/ is not committed. The last patch is this project's: hyphenation, and text widths rounded up.
set -e
cd "$(dirname "$0")"; P=$PWD/patches; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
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
for t in blitz stylo taffy blitz-text; do (cd vendor && patch -p0 -s < "$P/$t.diff"); done
