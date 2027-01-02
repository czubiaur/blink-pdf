# blink-pdf
A ridiculously fast, lightweight PDF reader built with Rust and PDFium.

## Phase 1 on Apple Silicon

Use a Rust toolchain supporting edition 2024. From the repository root, run

```sh
sh scripts/setup-pdfium.sh
cargo test --locked
cargo build --release --locked
target/release/blink tests/fixtures/rect.pdf example.png
```

The setup script downloads the non-V8 [macOS ARM64 PDFium archive](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8179)
(160.0.8179.0), checks its pinned SHA-256 before extraction and installs it
under ignored `native/pdfium/`. Keep its LICENSE and licenses/ notices together.
The packaging is MIT licensed and PDFium uses a BSD-style license with additional
third-party notices. Review those before redistribution.

Blink loads only `native/pdfium/lib/libpdfium.dylib` from the build-time project
root. Rebuild if you move the checkout. No system install or runtime download
is needed. When upgrading, update the script URL and digest together with the
matching pdfium-render API feature in Cargo.toml. Keep thread_safe enabled for
PDFium initialization in 0.9.8. Both Rust dependencies offer MIT or Apache-2.0.

### Usage

`blink <input.pdf> [output.png]` writes a new file, defaulting to `page-1.png`
in the current directory. Existing files are protected. Choose a fresh name
on subsequent runs. Password entry is unsupported. Page one is scaled to
1600 pixels wide, with height rounded to the nearest pixel. Heights outside
1–16384 pixels are rejected to limit bitmap size.

The synthetic fixture contains a red rectangle on white and a blank second
page. The test checks the page count, 1600 × 2400 output and decoded pixels.
It requires the local library.

The four elapsed times cover library loading and initialization, document
opening including page count, page loading and rendering including RGBA
conversion, and PNG encoding in memory. Disk output is excluded. PDFium can
read the document lazily, so rendering can include file reads.
