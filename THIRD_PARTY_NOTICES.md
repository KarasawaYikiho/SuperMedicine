# Third-party notices

## Windows native application

The Rust edition uses Ratatui and Crossterm for terminal interaction, Axum and Tokio for local HTTP, Wry and Tao for the Windows desktop, rusqlite with bundled SQLite for local storage, and resvg for rendering. The Windows archive includes `NATIVE_NOTICES.txt`. You can also read these notices with `SuperMedicineNative.exe license --third-party`.

The notices cover the Windows dependency graph in `Cargo.lock`, the Rust 1.101.0 standard library, the Microsoft WebView2 loader and bundled components. Each crate entry links to its source archive, including the unmodified [option-ext 0.2.0 source under MPL-2.0](https://static.crates.io/crates/option-ext/option-ext-0.2.0.crate). Maintainers can reproduce the text with `python scripts/maintainers/native_notices.py --check` after fetching the locked Cargo packages.

## Compatibility terminal UI

The compatibility terminal UI uses [OpenTUI](https://github.com/anomalyco/opentui) for rendering, layout, input and cleanup. `package-lock.json` pins the npm packages. Their original license texts, copyright notices and attribution files are in `core/tui/notices/`. Each dependency has its own directory. The OpenTUI packages share the `opentui/` directory.

| Package | License | Role |
| --- | --- | --- |
| `@opentui/core` 0.9.19 | MIT | Terminal runtime |
| `@opentui/core-*` 0.9.19 | MIT AND LGPL-2.1-or-later | Native libraries for macOS, Windows and Linux on x64 and arm64, including Linux musl builds |
| `ansi-regex`, `bun-ffi-structs`, `emoji-regex`, `get-east-asian-width`, `string-width`, `strip-ansi`, `web-tree-sitter` | MIT | Runtime and peer dependencies |
| `diff` | BSD-3-Clause | Transitive dependency |
| `typescript` | Apache-2.0 | Tooling recorded in the lockfile |

### FFmpeg in the OpenTUI native libraries

The native packages statically link an unmodified, decode-only build of [FFmpeg 9.0.2](https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz), distributed under LGPL-2.1-or-later. See `core/tui/notices/opentui/LICENSE-FFMPEG` and `core/tui/notices/opentui/FFMPEG-SOURCE.md` for the license, source checksums, build configuration and instructions for relinking with modified FFmpeg. The other files in the same directory include the notices supplied for the native libraries' bundled components.

The Windows release ZIP provides the corresponding sources in `third-party/sources/`.

| Archive | Contents |
| --- | --- |
| `opentui-0.9.19.tar.gz` | [OpenTUI source and build scripts](https://github.com/anomalyco/opentui/tree/56d37916b2f37f72271c2b557e18b9221ef5dabd) for the pinned npm packages |
| `ffmpeg-9.0.2.tar.xz` | FFmpeg sources for the native video library |
| `zlib-1.4.tar.gz` | [zlib 1.4](https://zlib.net/fossils/zlib-1.4.tar.gz), selected by the pinned build script and linked into the Windows x64 library |
| `zlib-1.3.2.tar.gz` | Older version listed in the upstream `FFMPEG-SOURCE.md` |

To relink the Windows x64 library, extract OpenTUI on Linux or macOS and follow the prerequisites in `packages/native/README.md`. In `packages/native`, place the FFmpeg and zlib 1.4 archives in `.cache/ffmpeg/downloads/`. Extract FFmpeg to `.cache/ffmpeg/sources/ffmpeg-9.0.2/` and apply your changes there. With a fresh build cache, run the following commands.

```sh
bun scripts/build-ffmpeg.ts --target=x86_64-windows
zig build -Dlibrary-target=x86_64-windows-gnu -Doptimize=ReleaseFast -Drequire-video
```

Use the rebuilt `opentui.dll` in `node_modules/@opentui/core-win32-x64/` of a Windows source installation. Run `npm run opentui:smoke` to check the replacement. The pinned [FFmpeg build script](https://github.com/anomalyco/opentui/blob/56d37916b2f37f72271c2b557e18b9221ef5dabd/packages/native/scripts/build-ffmpeg.ts) documents the source checksums, toolchain and configuration.

MITNC-1.0 applies to SuperMedicine's own code. Third-party components retain their upstream licenses, including the rights to modify and relink LGPL components and to reverse engineer for debugging those modifications.

## MIT License — OpenTUI

Copyright (c) 2025 opentui

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to use,
copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the
Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
