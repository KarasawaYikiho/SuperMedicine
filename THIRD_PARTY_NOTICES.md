# Third-party software and source code

[MITNC-1.0](LICENSE) covers SuperMedicine's own code. Each dependency retains its upstream license. Recipients may modify and relink LGPL components and reverse engineer the application to debug those modifications.

## Native application

The Windows ZIP includes [NATIVE_NOTICES.txt](NATIVE_NOTICES.txt). Run `SuperMedicineNative.exe license --third-party` to read the same notices from the application. They cover the Windows dependency graph in `Cargo.lock`, the Rust 1.101.0 standard library, the WebView2 loader and bundled components.

Ratatui and Crossterm provide terminal interaction. Axum and Tokio serve local HTTP. Wry and Tao host the Windows desktop. Storage uses rusqlite with bundled SQLite, and resvg renders graphics. The notices link each crate to its source, including the [unmodified MPL-2.0 source for option-ext 0.2.0](https://static.crates.io/crates/option-ext/option-ext-0.2.0.crate). With all locked crates available, maintainers can check the inventory with `python scripts/maintainers/native_notices.py --check`.

## Compatibility terminal

[OpenTUI](https://github.com/anomalyco/opentui) handles terminal layout, input, rendering and cleanup. The npm lockfile records the versions. `core/tui/notices/` contains the original licenses and attributions, grouped by package. OpenTUI variants share the `opentui/` folder.

| Package | License | Role |
| --- | --- | --- |
| `@opentui/core` 0.9.19 | MIT | Terminal runtime |
| `@opentui/core-*` 0.9.19 | MIT AND LGPL-2.1-or-later | Native libraries for macOS, Windows and Linux on x64 and arm64, including Linux musl builds |
| `ansi-regex`, `bun-ffi-structs`, `emoji-regex`, `get-east-asian-width`, `string-width`, `strip-ansi`, `web-tree-sitter` | MIT | Runtime and peer dependencies |
| `diff` | BSD-3-Clause | Transitive dependency |
| `typescript` | Apache-2.0 | Tooling recorded in the lockfile |

## FFmpeg sources and relinking

OpenTUI's native libraries statically link an unmodified, decode-only build of [FFmpeg 9.0.2](https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz) under LGPL-2.1-or-later. The files `core/tui/notices/opentui/LICENSE-FFMPEG` and `core/tui/notices/opentui/FFMPEG-SOURCE.md` provide the license, checksums and upstream build configuration. The Windows ZIP includes these archives under `third-party/sources/`.

| Archive | Contents |
| --- | --- |
| `opentui-0.9.19.tar.gz` | [OpenTUI source and build scripts](https://github.com/anomalyco/opentui/tree/56d37916b2f37f72271c2b557e18b9221ef5dabd) for the pinned npm packages |
| `ffmpeg-9.0.2.tar.xz` | FFmpeg sources for the native video library |
| `zlib-1.4.tar.gz` | [zlib 1.4](https://zlib.net/fossils/zlib-1.4.tar.gz), selected by the pinned build script and linked into the Windows x64 library |
| `zlib-1.3.2.tar.gz` | Older version listed in the upstream `FFMPEG-SOURCE.md` |

### Replace FFmpeg in the Windows x64 library

1. Extract OpenTUI on Linux or macOS. Install the prerequisites listed in `packages/native/README.md` and enter `packages/native`.
2. Place the FFmpeg and zlib 1.4 archives in `.cache/ffmpeg/downloads/`. Extract FFmpeg into `.cache/ffmpeg/sources/ffmpeg-9.0.2/` and apply your changes there.
3. Use a fresh build cache and the [pinned build script](https://github.com/anomalyco/opentui/blob/56d37916b2f37f72271c2b557e18b9221ef5dabd/packages/native/scripts/build-ffmpeg.ts).

```sh
bun scripts/build-ffmpeg.ts --target=x86_64-windows
zig build -Dlibrary-target=x86_64-windows-gnu -Doptimize=ReleaseFast -Drequire-video
```

Copy the resulting `opentui.dll` into `node_modules/@opentui/core-win32-x64/` of a Windows source installation. Run `npm run opentui:smoke` to verify the replacement.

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
