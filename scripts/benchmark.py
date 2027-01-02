"""Run serial macOS measurements from the checkout root."""
import argparse
import csv
import hashlib
import re
import statistics
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path

from corpus import CASES, ROOT, generate


def stats(values):
    values = sorted(values)
    n = len(values)

    def percentile(p):
        return values[(n * p - 1) // 100]

    return [n, values[0], statistics.median(values), statistics.mean(values),
            percentile(95), percentile(99) if n >= 100 else "", values[-1]]


def measure(path, width, page, iterations, png):
    cmd = ["/usr/bin/time", "-l", "target/release/blink", "--bench", str(path),
           str(width), str(page), str(iterations)]
    if png:
        cmd.append("--png")
    run = subprocess.run(cmd, capture_output=True, text=True)
    if run.returncode:
        raise SystemExit(run.stderr)
    rss = re.search(r"(\d+)\s+maximum resident set size", run.stderr)
    if not rss:
        raise SystemExit("Missing macOS RSS counter: " + run.stderr)
    rows = [list(map(int, line.split(","))) for line in run.stdout.splitlines()]
    if len(rows) != iterations:
        raise SystemExit("Unexpected sample count")
    return rows, int(rss[1])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("-n", type=int, default=100)
    parser.add_argument("--widths", type=int, nargs="+", default=[800, 1600, 2400])
    parser.add_argument("--modes", nargs="+", choices=["fresh", "reuse"], default=["fresh", "reuse"])
    parser.add_argument("--png", action="store_true")
    args = parser.parse_args()
    if args.n < 30:
        parser.error("Use at least 30 samples")
    subprocess.run(["cargo", "build", "--release", "--locked"], check=True)
    generate()
    out = Path(tempfile.mkdtemp(prefix="png-" if args.png else "rgba-", dir=ROOT))
    print("Results:", out, flush=True)
    with (out / "environment.txt").open("w") as log:
        print(args, file=log, flush=True)
        for cmd in ["sysctl machdep.cpu.brand_string hw.memsize hw.model", "uname -m",
                    "sw_vers", "rustc -V", "cat native/pdfium/VERSION"]:
            subprocess.run(cmd.split(), stdout=log, check=True)
        for name in CASES:
            path = ROOT / f"{name}.pdf"
            print(name, hashlib.sha256(path.read_bytes()).hexdigest(), file=log)

    with (out / "raw.csv").open("w") as raw, (out / "summary.csv").open("w") as summary:
        samples, report = csv.writer(raw), csv.writer(summary)
        keys = ["mode", "document", "bytes", "page", "width", "height"]
        stages = ["init", "open", "render", "convert", "encode", "total"]
        samples.writerow(keys + ["iteration", "process_peak_bytes"] + [s+"_ns" for s in stages])
        report.writerow(keys + ["peak_bytes", "stage_ms", "n", "min", "median", "mean", "p95", "p99", "max"])
        for mode in args.modes:
            for name, pages in CASES.items():
                for page in pages:
                    for width in args.widths:
                        run_case(args, mode, name, page, width, stages, samples, report)


def run_case(args, mode, name, page, width, stages, samples, report):
    path = ROOT / f"{name}.pdf"
    size = path.stat().st_size
    values = defaultdict(list)
    peak = 0
    repeats = 1 if mode == "fresh" else args.n
    for offset in range(0, args.n, repeats):
        rows, rss = measure(path, width, page, repeats, args.png)
        peak = max(peak, rss)
        for iteration, index, w, h, *times in rows:
            key = [mode, name, size, index, w, h]
            if iteration > 1:
                times[:2] = [None, None]  # once per process
            if not args.png:
                times[4] = None
            samples.writerow(key + [offset + iteration, rss] + times)
            for stage, ns in zip(stages, times):
                if ns is not None:
                    values[stage].append(ns / 1e6)
    for stage, series in values.items():
        report.writerow(key + [peak, stage] + stats(series))
    print(mode, name, page, width, "median ms", statistics.median(values["total"]),
          "peak MiB", round(peak/2**20, 2), flush=True)


if __name__ == "__main__":
    main()
