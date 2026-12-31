# SPDX-License-Identifier: GPL-3.0-or-later
"""Time fresh CLI processes without flushing OS caches. No third-party modules.

python tests/paper_bench.py --vez PATH --tinymist PATH --runs 7
"""
import argparse
import json
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import tempfile
import time


def fixture(root, pages, chapters=False):
    """Use Live.cjs's A4/pagebreak pattern with distinct source for every page."""
    root.mkdir()
    main = root / "main.typ"
    parts = []
    for n in range(1, pages + 1):
        parts.append(
            f"= Measurement {n} <reading-{n}>\n\n"
            f"Series {n} follows the linear model $y = {n} x + 1$.\n\n"
            f"#table(columns: 2, [Input], [Reading], [0], [1], [1], [{n + 1}])\n"
        )
    # No counter resets. Both compile paths fail if any page overflows.
    parts[-1] += f"\n#context assert(counter(page).final().first() == {pages})\n"
    if chapters:
        for i, part in enumerate(parts):
            (root / f"part-{i}.typ").write_text(part, encoding="utf-8", newline="\n")
        parts = [f'#include "part-{i}.typ"' for i in range(pages)]
    (root / "章.typ").write_text("\n#pagebreak()\n".join(parts), encoding="utf-8", newline="\n")
    main.write_text('#set page(paper: "a4")\n#include "章.typ"\n', encoding="utf-8", newline="\n")
    return main


def timed(name, command, cwd):
    env = os.environ.copy()
    env.pop("TYPST_FONT_PATHS", None)
    start = time.perf_counter_ns()
    try:
        result = subprocess.run(command, cwd=cwd, env=env, capture_output=True,
                                stdin=subprocess.DEVNULL, timeout=150)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise SystemExit(f"{name}: {type(exc).__name__}") from None
    elapsed = (time.perf_counter_ns() - start) / 1_000_000
    if result.returncode:
        raise SystemExit(f"{name}: exit {result.returncode}")
    return elapsed, result.stdout


def summary(samples):
    return {
        "first_ms": round(samples[0], 3),
        "median_ms": round(median(samples), 3),
        "samples_ms": [round(x, 3) for x in samples],
    }


def benchmark(args, work, pages):
    source = fixture(work / str(pages), pages, args.chapters)
    pdf = work / "output.pdf"
    check = [args.vez, "check", source, "--json", "--ignore-system-fonts"]
    modes = [
        ("source_only", [*check, "--source-only"]),
        ("full", [*check, "--tinymist", args.tinymist]),
        ("tinymist", [args.tinymist, "compile", "--ignore-system-fonts",
                      "--root", source.parent, source, pdf]),
    ]
    samples = {mode: [] for mode, _ in modes}
    for index in range(args.runs):
        # Rotate which process runs first to distribute ordering effects.
        shift = index % len(modes)
        for mode, command in modes[shift:] + modes[:shift]:
            elapsed, output = timed(mode, command, work)
            if mode == "tinymist":
                with pdf.open("rb") as stream:
                    if stream.read(5) != b"%PDF-":
                        raise SystemExit("Tinymist did not write a PDF")
                pdf.unlink()
            else:
                report = json.loads(output)
                expected = "checked" if mode == "full" else "not_run"
                if (report["coverage"]["compile"] != expected
                        or (mode == "full" and report["success"] is not True)
                        or len(report["headings"]) != pages):
                    raise SystemExit(f"{mode}: incomplete {pages}-page report")
            samples[mode].append(elapsed)
    return {"pages": pages, **{key: summary(values) for key, values in samples.items()}}


def compare(args, work):
    """Interleave processes on a single fixture. Drop two explicit warm-ups."""
    source = fixture(work / "40", 40, args.chapters)
    versions = [("baseline", args.baseline), ("current", args.vez)]
    results = {name: {"bytes": path.stat().st_size} for name, path in versions}
    for index in range(args.runs + 2):
        for mode, flags in [("source_only", ["--source-only"]), ("full", ["--tinymist", args.tinymist]), ("help", [])]:
            for name, path in (versions[::-1] if index % 2 else versions):
                cmd = [path, "check", source, "--ignore-system-fonts", "--json", *flags] if flags else [path, "--help"]
                elapsed, data = timed(mode, cmd, work)
                if flags:
                    report = json.loads(data)
                    if (len(report["headings"]) != 40 or not report["ok"]
                            or (mode == "full" and report["success"] is not True)):
                        raise SystemExit(f"{name}: incomplete report")
                if index >= 2:
                    results[name].setdefault(mode, []).append(elapsed)
    for row in results.values():
        for mode in ("source_only", "full", "help"):
            row[mode] = summary(row[mode])
    return {"os": platform.system(), "arch": platform.machine(), "pages": 40, "chapters": args.chapters, "runs": args.runs,
            "timing": "interleaved fresh processes, OS caches retained, two warm-ups per command", **results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vez", type=Path, required=True)
    parser.add_argument("--tinymist", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, help="Alternate with an earlier CLI on the same 40-page document")
    parser.add_argument("--chapters", action="store_true", help="Place each page in a separate included file")
    parser.add_argument("--runs", type=int, default=7)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    args.vez = args.vez.resolve()
    args.tinymist = args.tinymist.resolve()
    with tempfile.TemporaryDirectory(prefix="vez-bench-") as tmp:
        work = Path(tmp).resolve()
        if args.baseline is not None:
            args.baseline = args.baseline.resolve()
            print(json.dumps(compare(args, work), indent=2))
            return
        help_ms = [timed("help", [args.vez, "--help"], work)[0] for _ in range(args.runs)]
        result = {
            "os": platform.system(), "arch": platform.machine(), "runs": args.runs,
            "chapters": args.chapters,
            "timing": "wall clock, fresh processes, OS caches retained",
            "help": summary(help_ms),
            "documents": [benchmark(args, work, pages) for pages in (12, 40)],
        }
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
