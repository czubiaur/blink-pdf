# Blink

Blink is a local PDF reader for Apple Silicon Macs. It uses Rust and PDFium
to render pages and Metal to display them. You can also export the first page
as a PNG or run the rendering benchmarks from the command line.

## Launch the viewer

With Rust 1.95 or newer installed, run these commands from the repository root.
The setup script downloads and verifies PDFium once. Blink runs offline.

```sh
sh scripts/setup-pdfium.sh
cargo build --release --locked
target/release/blink
```

Choose **Open…**, press **Cmd+O**, or drop a PDF onto the window. To open a
file directly, use `--view`. Try the included two-page sample first.

```sh
target/release/blink --view tests/fixtures/rect.pdf
```

| Action | Controls |
| --- | --- |
| Scroll continuously | Trackpad or mouse wheel |
| Previous or next page | Prev / Next, left / right arrows, Page Up / Page Down |
| First or last page | Home / End |
| Zoom in or out | Pinch, + / − buttons, Cmd+Plus / Cmd+Minus |
| Fit width (100%) | Cmd+1 |
| Fit the whole page | Cmd+0 |
| Close Blink | Cmd+W or Cmd+Q |

## What to expect

Blink renders visible pages on one background worker. As you zoom or resize,
the existing image moves with the page. It may look soft briefly while the
worker renders a sharper replacement. At high zoom, Blink renders just the
visible area over a full-page preview, switching between the two images as
you scroll. Scans are limited by the resolution of the original image.

- Blink reads page sizes when opening a PDF. Large documents can take longer
  to open, and switching files can wait for work already in progress.
  The viewer accepts up to 100,000 pages and has no password prompt.
- Large windows and extreme zoom levels can require downscaling. Each render
  is limited to about 8 million pixels and at most 8192 pixels per side.
  Visible targets share a 16-million-pixel budget.
- The 128 MiB limit covers retained page textures. PDFium buffers, uploads
  and other GPU work use additional memory.

## PDFium setup

The setup script downloads the non-V8 [macOS ARM64 PDFium archive](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8179)
(160.0.8179.0), checks its pinned SHA-256 before extraction and installs it
under ignored `native/pdfium/`. Keep its LICENSE and licenses/ notices together.
The packaging is MIT licensed and PDFium uses a BSD-style license with additional
third-party notices. Review those before redistribution.

Blink loads only `native/pdfium/lib/libpdfium.dylib` from the build-time project
root. Rebuild if you move the checkout. No system install or runtime download
is needed. When upgrading, update the script URL and digest together with the
matching pdfium-render API feature in Cargo.toml. Keep thread_safe enabled for
PDFium initialization in 0.9.8.

## Export a PNG

Omit `--view` to export the first page.

```sh
target/release/blink tests/fixtures/rect.pdf example.png
```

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

## Phase 2 performance baseline

Run from the checkout root on Apple Silicon with PDFium installed and Python
3.9+ (standard library only). The commands use Apple’s Python 3.9.6. Both commands build the locked release executable
and regenerate synthetic PDFs. Keep other system activity low.

```sh
/usr/bin/python3 -B scripts/benchmark.py
/usr/bin/python3 -B scripts/benchmark.py -n 30 --png --widths 1600 --modes reuse
```

The first command measures 100 requests per case at widths 800, 1600 and 2400
in both modes. The second includes PNG compression in memory. No benchmark
writes rendered images. Each run creates a new ignored directory under `target/bench/`
with an `rgba-` or `png-` prefix and prints its location.

The [Phase 2 reference](benchmarks/results/phase-2-v1/) contains the original
3,600 RGBA and 180 PNG measurements from the two commands above. The driver
never writes to this directory. Keep this snapshot unchanged and use a new
version for future published baselines. To read the compressed samples, run
`gzip -dc benchmarks/results/phase-2-v1/rgba/raw.csv.gz | less` (or use `png`).

- `environment.txt` records settings, system and tool versions, and PDF hashes.
- `raw.csv` records nanoseconds, input bytes, zero-based page, pixel dimensions
  and process peak RSS in bytes. Empty timing cells indicate skipped work.
- `summary.csv` reports milliseconds by stage with sample count, minimum,
  median (middle pair averaged for even counts), arithmetic mean, nearest-rank
  P95 and P99 (sorted one-based rank ceil(p × n)), and maximum. P99 is blank
  below 100 samples. All measured samples are retained, including outliers.
  For one-time setup in reuse mode, n=1 is a single observation.

### Workloads and timing boundaries

`scripts/corpus.py` creates three pages of Helvetica text (index 0 measured),
a full-page synthetic 1200 × 1600 RGB raster (index 0), 500 text pages
(index 499), and mixed portrait, landscape and square pages (indices 0–2).
The repetitive raster compresses easily and is not representative of photographic
scans. These exploratory workloads do not establish general performance guarantees.

Each case uses one document, page and width. Processes run sequentially.
**Fresh** starts a new Blink process for each sample without a warm-up. Total
time runs from before PDFium binding to the ready RGBA or PNG result. It
excludes process launch, argument parsing, logging, output I/O and teardown.
The OS filesystem and font caches may already be warm. **Reuse** initializes
and opens once per case, runs one unmeasured warm-up, then measures each
request from page lookup to ready result. Setup is recorded once and excluded
from these totals. PDFium may retain internal state. Blink adds no cache.

Rendering includes page lookup, sizing and rasterization. Conversion measures
`as_rgba_bytes()`, including the owned copy from PDFium. Totals also include
returning from the renderer and dropping the page and bitmap. Stage percentiles
are independent and should not be added together.

macOS `/usr/bin/time -l` measures the entire Blink process, including warm-up
and setup. The summary gives the largest process peak per case. Reuse rows
share one process peak. A single RGBA buffer uses width × height × 4 bytes.
The native bitmap and Rust copy coexist during conversion. Each is limited
to 100 MiB and 16384 pixels per side. Document data, decoder allocations,
fonts and optional PNG buffers contribute additional memory.

### Individual requests

```sh
target/release/blink --bench tests/fixtures/rect.pdf 1600 0,1 100
target/release/blink --bench tests/fixtures/rect.pdf 800 1 1 --png
```

Syntax is `--bench FILE WIDTH PAGES ITERATIONS [--png]`. A single page with
one iteration selects fresh timing. Otherwise Blink warms up each listed page
once, then cycles through the list in order for each iteration. Headerless CSV
columns are iteration, page, width, height, init, open, render, convert, encode
and total. Durations are nanoseconds. Setup values repeat for the process and
disabled encoding is zero. Use the Python driver for independent process runs,
memory measurements and aggregated statistics.
