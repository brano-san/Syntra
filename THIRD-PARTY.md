# Third-party notices

## Application icon

The Windows ICO, Linux hicolor PNGs and macOS ICNS in `assets/icon` come from
the owner-supplied `Happy-End-Icons.zip`. Its notes identify the source as the
cover of [HAPPY END by zx724 & helmxnq](https://music.apple.com/us/album/happy-end-single/6803443910).
The illustrator and permission to redistribute this artwork have not been
confirmed. The MIT license for the code does not grant rights to the artwork.

## Flit

The Syntra renderer incorporates code extracted from [Flit at commit 5640e533](https://github.com/brano-san/Flit/tree/5640e533), distributed under the MIT license. Both columns use paths relative to the repository root.

| Syntra target | Flit sources |
| --- | --- |
| `crates/syntra-gfx/src/render.rs` | `crates/flit-core/src/render.rs` |
| `crates/syntra-gfx/src/atlas.rs` | `crates/flit-core/src/atlas.rs` |
| `crates/syntra-gfx/src/text.rs` | `crates/flit-core/src/text.rs` |
| `crates/syntra-windows/build.rs` | `crates/flit-platform-windows/build.rs` |
| `crates/syntra-windows/shaders/ui.hlsl` | `crates/flit-platform-windows/shaders/ui.hlsl` |
| `crates/syntra-windows/src/d3d.rs` | `crates/flit-platform-windows/src/d3d.rs` |
| `crates/syntra-windows/src/dwrite.rs` | `crates/flit-platform-windows/src/dwrite.rs` |
| `crates/syntra-windows/src/threading.rs` | `crates/flit-platform-windows/src/threading.rs` |
| `crates/syntra-windows/src/window.rs` | `crates/flit-platform-windows/src/window.rs`, `crates/flit-platform-windows/src/window/messages.rs` |
| `crates/syntra-windows/src/window/messages.rs` | `crates/flit-platform-windows/src/window/messages.rs`, `crates/flit-platform-windows/src/window.rs` |
| `crates/syntra-windows/src/context.rs` | `crates/flit-platform-windows/src/window.rs` |
| `crates/syntra-windows/src/clipboard.rs` | `crates/flit-platform-windows/src/clipboard.rs` |
| `crates/syntra-windows/src/dragdrop.rs` | `crates/flit-platform-windows/src/dragdrop.rs` |
| `crates/syntra-windows/src/uia.rs` | `crates/flit-platform-windows/src/uia.rs` |

```
MIT License

Copyright (c) 2026 Andrey

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Aster

The native background composition and settings in Syntra adapt parts of
[Aster at 7c76604](https://github.com/brano-san/Aster/tree/7c76604).
The original sources include `crates/aster-platform-windows/src/d3d.rs`,
`crates/aster-platform-linux/src/{gl,window}.rs` and the Aster core files
`app/style.rs`, `settings/{catalog,geometry,input}.rs`, `settings_search.rs`
and `shortcut_capture.rs`.

```text
MIT License

Copyright (c) 2026 Andrey

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Icons

`crates/syntra-linux/assets/SyntraIcons.ttf` is described in [its license file](crates/syntra-linux/assets/LICENSE-SyntraIcons.txt).

## Crates

Runtime dependencies of the Windows and Linux builds, taken from `cargo metadata`. All of them allow redistribution in an MIT project. `libsqlite3-sys` bundles SQLite, which is in the public domain.

| License | Crates |
| --- | --- |
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident 1.0.27 |
| 0BSD OR MIT OR Apache-2.0 | adler2 2.0.1 |
| Apache-2.0 | gethostname 1.1.0, glutin 0.32.3, glutin_egl_sys 0.7.1, unicode-linebreak 0.1.5, winit 0.31.0-beta.5, winit-common 0.31.0-beta.5, winit-core 0.31.0-beta.5, winit-wayland 0.31.0-beta.5, winit-x11 0.31.0-beta.5 |
| Apache-2.0 AND MIT | dpi 0.1.2 |
| Apache-2.0 OR MIT | pin-project-lite 0.2.19, polling 3.12.0, swash 0.2.11, yazi 0.2.2, zeno 0.3.3 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | linux-raw-sys 0.12.1, rustix 1.1.7 |
| ISC | libloading 0.8.9, libloading 0.9.1 |
| MIT | block2 0.6.2, bytes 1.12.2, calloop 0.14.5, calloop-wayland-source 0.4.2, dlib 0.5.3, generic-array 0.14.7, harfrust 0.16.2, libsqlite3-sys 0.35.0, objc2 0.6.5, objc2-encode 4.1.0, objc2-foundation 0.3.2, pulldown-cmark 0.13.6, quick-xml 0.41.0, rusqlite 0.37.0, simd-adler32 0.3.10, smithay-client-toolkit 0.21.1, synstructure 0.14.0, tracing 0.1.45, tracing-core 0.1.37, wayland-backend 0.3.17, wayland-client 0.31.15, wayland-csd-frame 0.3.0, wayland-cursor 0.31.14, wayland-protocols 0.32.13, wayland-protocols-experimental 20251230.0.3, wayland-protocols-misc 0.3.12, wayland-protocols-plasma 0.3.12, wayland-protocols-wlr 0.3.12, wayland-scanner 0.31.11, wayland-sys 0.31.11, x11-dl 2.21.0, xcursor 0.3.12, xkbcommon-dl 0.4.2, zmij 1.0.23 |
| MIT OR Apache-2.0 | as-raw-xcb-connection 1.0.1, base64 0.22.1, bitflags 2.13.2, block-buffer 0.10.4, borsh 1.9.0, cfg-if 1.0.5, cobs 0.3.0, cpufeatures 0.2.17, crc32fast 1.5.6, crossbeam-channel 0.5.17, crossbeam-utils 0.8.23, crypto-common 0.1.7, digest 0.10.7, downcast-rs 1.2.1, embedded-io 0.4.0, embedded-io 0.6.1, errno 0.3.15, fallible-iterator 0.3.0, fallible-streaming-iterator 0.1.9, fdeflate 0.3.7, flate2 1.1.11, font-types 0.12.7, gif 0.14.2, hashbrown 0.15.5, hashbrown 0.17.2, hashlink 0.10.0, image-webp 0.2.5, itoa 1.0.19, keyboard-types 0.8.3, libc 0.2.192, log 0.4.35, memmap2 0.9.12, once_cell 1.21.4, percent-encoding 2.3.2, png 0.18.1, postcard 1.2.0, proc-macro2 1.0.109, quick-error 2.0.1, quote 1.0.47, read-fonts 0.47.0, scoped-tls 1.0.1, serde 1.0.230, serde_core 1.0.230, serde_derive 1.0.230, serde_json 1.0.157, sha2 0.10.9, skrifa 0.50.0, smallvec 1.16.7, smol_str 0.3.7, stable_deref_trait 1.2.1, syn 2.0.119, syn 3.0.10, thiserror 2.0.24, thiserror-impl 2.0.24, typenum 1.20.1, unicase 2.10.0, unicode-bidi 0.3.18, unicode-segmentation 1.14.0, weezl 0.1.12, windows 0.101.0, windows-collections 0.101.0, windows-core 0.101.0, windows-future 0.101.0, windows-implement 0.101.0, windows-interface 0.101.0, windows-link 0.101.0, windows-numerics 0.101.0, windows-reference 0.101.0, windows-result 0.101.0, windows-strings 0.101.0, windows-threading 0.101.0, windows-time 0.101.0, x11rb 0.14.0, x11rb-protocol 0.14.0 |
| MIT OR Apache-2.0 OR Zlib | cursor-icon 1.2.0, glow 0.18.0, raw-window-handle 0.6.2, xkeysym 0.2.1, zune-core 0.5.6, zune-jpeg 0.5.19 |
| MIT OR Zlib OR Apache-2.0 | miniz_oxide 0.8.9, miniz_oxide 0.9.1 |
| Unicode-3.0 | yoke 0.8.4, yoke-derive 0.8.4, zerofrom 0.1.8, zerofrom-derive 0.1.8 |
| Unlicense OR MIT | byteorder-lite 0.1.0, memchr 2.8.4 |
| Zlib | foldhash 0.1.5, foldhash 0.2.0, zlib-rs 0.6.10 |
| Zlib OR Apache-2.0 OR MIT | bytemuck 1.25.2, bytemuck_derive 1.12.1, dispatch2 0.3.1, objc2-core-foundation 0.3.2 |
