# Third-party notices

## Flit

The Melro renderer incorporates code extracted from [Flit at commit 5640e533](https://github.com/brano-san/Flit/tree/5640e533), distributed under the MIT license. Both columns use paths relative to the repository root.

| Melro target | Flit sources |
| --- | --- |
| `crates/melro-gfx/src/render.rs` | `crates/flit-core/src/render.rs` |
| `crates/melro-gfx/src/atlas.rs` | `crates/flit-core/src/atlas.rs` |
| `crates/melro-gfx/src/text.rs` | `crates/flit-core/src/text.rs` |
| `crates/melro-windows/build.rs` | `crates/flit-platform-windows/build.rs` |
| `crates/melro-windows/shaders/ui.hlsl` | `crates/flit-platform-windows/shaders/ui.hlsl` |
| `crates/melro-windows/src/d3d.rs` | `crates/flit-platform-windows/src/d3d.rs` |
| `crates/melro-windows/src/dwrite.rs` | `crates/flit-platform-windows/src/dwrite.rs` |
| `crates/melro-windows/src/threading.rs` | `crates/flit-platform-windows/src/threading.rs` |
| `crates/melro-windows/src/window.rs` | `crates/flit-platform-windows/src/window.rs`, `crates/flit-platform-windows/src/window/messages.rs` |
| `crates/melro-windows/src/window/messages.rs` | `crates/flit-platform-windows/src/window/messages.rs`, `crates/flit-platform-windows/src/window.rs` |
| `crates/melro-windows/src/context.rs` | `crates/flit-platform-windows/src/window.rs` |
| `crates/melro-windows/src/clipboard.rs` | `crates/flit-platform-windows/src/clipboard.rs` |
| `crates/melro-windows/src/dragdrop.rs` | `crates/flit-platform-windows/src/dragdrop.rs` |
| `crates/melro-windows/src/uia.rs` | `crates/flit-platform-windows/src/uia.rs` |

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
