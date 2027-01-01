"""Generate Windows notices from locked Cargo archives and pinned upstream material.

Run with Python 3.11+ after cargo fetch --locked. Use --rustc-archive for a
local copy of the official Windows rustc tar.xz. No build or extraction to disk.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import io
import json
import re
import subprocess
import tarfile
import tomllib
import urllib.request
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "NATIVE_NOTICES.txt"
TARGET = "x86_64-pc-windows-msvc"
RUST = "1.101.0"
RUSTC = f"rustc-{RUST}-{TARGET}"
LICENCE = re.compile(
    r"^(?:licen[cs]e|copying|authors|notice|unlicense|copyright|patents)(?:$|[._-])", re.I
)
PDF = {"adobe-cmap-parser", "pdf-extract", "type1-encoding-parser"}
WEBVIEW = {"webview2-com", "webview2-com-macros", "webview2-com-sys"}
SDK = "1.0.3800.47"


def verified(data: bytes, digest: str, source: str) -> bytes:
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Unexpected SHA-256 for {source}")
    return data


def fetch(url: str, digest: str) -> bytes:
    with urllib.request.urlopen(url, timeout=90) as response:
        return verified(response.read(), digest, url)


def rust_library(archive: Path | None, register) -> str:
    url = f"https://static.rust-lang.org/dist/{RUSTC}.tar.xz"
    digest = "53cc02e86e43f2c41a73a12f4e585ba17421cb3dab492c88cf92152d0a74ac6e"
    data = verified(archive.read_bytes(), digest, url) if archive else fetch(url, digest)
    resources = {"LICENSE-MIT", "LICENSE-APACHE", "rustc/share/doc/rust/COPYRIGHT-library.html"}
    texts = {}
    with tarfile.open(fileobj=io.BytesIO(data), mode="r|xz") as dist:
        for item in dist:
            name = item.name.removeprefix(RUSTC + "/")
            if name in resources and item.isfile():
                texts[name] = dist.extractfile(item).read().decode("utf-8")
                if len(texts) == len(resources):
                    break
    refs = [register(texts[key]) for key in ("LICENSE-MIT", "LICENSE-APACHE")]
    # Preserve the standard library's dependency list and map its repeated
    # HTML notice blocks into the same text index as application dependencies.
    details = texts["rustc/share/doc/rust/COPYRIGHT-library.html"]
    details = details.split("<h1>", 1)[1].split("</body>", 1)[0]
    details = re.sub(
        r"<pre>(.*?)</pre>", lambda m: register(html.unescape(m[1])), details, flags=re.S
    )
    plain = html.unescape(re.sub(r"<[^>]+>", "", details))
    lines = "\n".join(s.strip() for s in plain.splitlines() if s.strip())
    return f"Rust {RUST} standard library  {' '.join(refs)}\n{url}\n{lines}"


def supplemental(register, loader_path: Path) -> dict[str, list[str]]:
    webview = fetch(
        "https://raw.githubusercontent.com/wravery/webview2-rs/"
        "edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE",
        "0dcf41516e608bbcb6cdc5229feb7b86fe4a643b85e7df251133c93408fdac73",
    )
    sdk = fetch(
        f"https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/{SDK}/"
        f"microsoft.web.webview2.{SDK}.nupkg",
        "56c9f26bdd07916a2d1949fb58a5c7e434dfa1173577dca879206050c4e718db",
    )
    with zipfile.ZipFile(io.BytesIO(sdk)) as bundle:
        sdk_refs = [register(bundle.read(name).decode("utf-8")) for name in ("LICENSE.txt", "NOTICE.txt")]
        loader = bundle.read("build/native/x64/WebView2LoaderStatic.lib")
        if loader != loader_path.read_bytes():
            raise ValueError("WebView2 loader and SDK notices do not match")
    # These three crates and their upstream source revisions declare MIT
    # in Cargo.toml but ship no separate license text.
    mit = fetch(
        "https://raw.githubusercontent.com/spdx/license-list-data/v3.27.0/text/MIT.txt",
        "b05785f9f18e6716bab63424b11454513b9943a222595b70411009202fc592b5",
    ).decode("utf-8").replace("<year> <copyright holders>", "Jeff Muizelaar and contributors")
    adobe = fetch(
        "https://raw.githubusercontent.com/adobe-type-tools/agl-aglfn/"
        "4036a9ca80a62f64f9de4f7321a9a045ad0ecfd6/glyphlist.txt",
        "a3b2f61ced9f3644cc0d4ecde5c59df34ca286c689d9484a43a710a81c466789",
    ).decode("utf-8")
    pdfbox = fetch(
        "https://raw.githubusercontent.com/apache/pdfbox/"
        "118911132fb9fbdb77b1baa0396f8bf9a6d102ae/NOTICE.txt",
        "40741b4ab76d77ba4fbc5e8759277169fb0ce281859d273075de6fd3a3588458",
    )
    pdf_refs = [register(mit)]
    web_refs = [register(webview.decode("utf-8"))]
    return {
        **dict.fromkeys(PDF, pdf_refs),
        **dict.fromkeys(WEBVIEW, web_refs),
        "webview2-com-sys": web_refs + sdk_refs,
        "pdf-extract": pdf_refs + [register(adobe.split("# Name:", 1)[0]), register(pdfbox.decode("utf-8"))],
    }


def generate(archive: Path | None) -> str:
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--format-version", "1", "--locked", "--offline",
        "--filter-platform", TARGET,
    ], cwd=ROOT))
    crates = sorted(
        (p for p in metadata["packages"] if p["source"]),
        key=lambda p: (p["name"], p["version"]),
    )
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8"))
    checksums = {(p["name"], p["version"]): p["checksum"] for p in lock["package"] if "checksum" in p}
    index = {}

    def register(text: str) -> str:
        normalized = "\n".join(line.rstrip() for line in text.splitlines()).strip()
        if not normalized or "\0" in normalized or "\ufffd" in normalized:
            raise ValueError("Invalid notice text")
        return index.setdefault(normalized, f"[{len(index) + 1:03d}]")

    rows = []
    bindings = next(p for p in crates if p["name"] == "webview2-com-sys")
    extra = supplemental(register, Path(bindings["manifest_path"]).parent / "x64/WebView2LoaderStatic.lib")
    for package in crates:
        name, version = package["name"], package["version"]
        source = Path(package["manifest_path"]).parent
        filename = f"{name}-{version}.crate"
        path = source.parents[2] / "cache" / source.parent.name / filename
        data = verified(path.read_bytes(), checksums[name, version], filename)
        refs = list(extra.get(name, []))
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as package_file:
            for item in sorted(package_file, key=lambda entry: entry.name):
                if item.isfile() and LICENCE.match(item.name.rsplit("/", 1)[-1]):
                    content = package_file.extractfile(item).read().decode("utf-8-sig")
                    refs.append(register(content))
        if not refs or not package["license"]:
            raise ValueError(f"Missing license or notice for {filename}")
        if name in PDF | WEBVIEW and package["license"] != "MIT":
            raise ValueError(f"Review supplemental notices for {filename}")
        source_url = f"https://static.crates.io/crates/{name}/{filename}"
        rows.append(f"{name} {version}  {package['license']}  {' '.join(dict.fromkeys(refs))}\n  {source_url}")
    std = rust_library(archive, register)
    header = f"""SuperMedicine | Windows native edition | Third-party notices

The {TARGET} Cargo dependency graph contains {len(crates)} third-party
packages, including build and development dependencies. Each entry lists the
upstream license expression, numbered notices and unmodified source archive.
The option-ext source is available under MPL-2.0 at its archive link below.
Bundled SQLite is in the public domain (https://sqlite.org/copyright.html).

The MIT text for adobe-cmap-parser, pdf-extract and type1-encoding-parser
follows their Cargo manifests and the SPDX MIT template. The pdf-extract
notices include Adobe Glyph List and Apache PDFBox attributions.
The webview2-com family uses the webview2-rs repository license. Its loader
also carries the Microsoft.Web.WebView2 {SDK} SDK license and notices.

Generated by scripts/maintainers/native_notices.py. Texts with identical
content after whitespace normalization appear once.
"""
    notices = "\n\n".join(f"{ref}\n{text}" for text, ref in index.items())
    return "\n\n".join([header.rstrip(), *rows, std, "LICENSES AND NOTICES", notices]) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc-archive", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = generate(args.rustc_archive).encode("utf-8")
    if args.check:
        if OUTPUT.read_bytes() != result:
            raise SystemExit("Native notices differ from the locked dependencies")
    else:
        OUTPUT.write_bytes(result)
    print(f"{OUTPUT.name}  {hashlib.sha256(result).hexdigest()}")
