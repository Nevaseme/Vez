# SPDX-License-Identifier: GPL-3.0-or-later
"""One explicit request on stdin. No manuscript paths, network or startup hooks."""
import base64
import csv
import io
import json
import math
import re
import sys
from html import escape
from xml.etree import ElementTree as ET

BLUE = "#11669a"
RED = "#c14928"
INK = "#1b2835"
COLORS = (BLUE, RED, "#007b68", "#8250a4", "#b37d14", "#446082")


def check(ok, message):
    if not ok:
        raise ValueError(message)


def fmt(n):
    return f"{n:.7g}"


def numbers(rows, skip_header=False):
    series = []
    for i, row in enumerate(rows):
        if not row or all(a is None or str(a).strip() == "" for a in row):
            continue
        try:
            point = [float(x) for x in row]
        except (ValueError, TypeError):
            if i == 0 and skip_header:
                continue
            raise ValueError(f"Non-numeric or missing value at row {i + 1}") from None
        check(len(point) >= 2 and all(math.isfinite(x) for x in point), f"Invalid row {i + 1}")
        series.append(point)
        check(len(series) <= 200000, "Limit: 200,000 points")
    check(len(series) >= 2, "At least two numeric rows are required")
    return series


def lines(data):
    rows = data.strip().splitlines()
    check(rows, "Enter data or open a file")
    delim = next((c for c in ("\t", ";", ",") if c in rows[0]), None)
    return csv.reader(rows, delimiter=delim) if delim else (r.split() for r in rows)


def label(x, y, value, anchor="middle", extra=""):
    return (f'<text x="{x:.2f}" y="{y:.2f}" text-anchor="{anchor}" {extra}>'
            f'{escape(str(value))}</text>')


def figure(body):
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="800" height="480" viewBox="0 0 800 480">'
            '<rect width="800" height="480" fill="white"/>'
            f'<g font-family="Arial, Yu Gothic UI, sans-serif" font-size="16" fill="{INK}">'
            + "".join(body) + '</g></svg>')


def ticks(lo, hi):
    step = 10 ** math.floor(math.log10((hi - lo) / 6))
    step *= next(s for s in (1, 2, 2.5, 5, 10) if s * step >= (hi - lo) / 6)
    return [n * step for n in range(math.ceil(lo / step), math.floor(hi / step) + 1)]


def reduce_line(points):
    if len(points) <= 3200:
        return points
    step = math.ceil(len(points) / 800)
    out = []
    for i in range(0, len(points), step):
        part = points[i:i + step]
        indexes = range(len(part))
        y = lambda j: part[j][1]
        out.extend(part[j] for j in sorted({0, len(part)-1, min(indexes, key=y), max(indexes, key=y)}))
    return out


def plot(series, xlabel, ylabel, reverse=False):
    """Each series is (label, points, style). Preserve narrow peaks in long traces."""
    xmin = min(x for _, pts, _ in series for x, _ in pts)
    xmax = max(x for _, pts, _ in series for x, _ in pts)
    ymin = min(y for _, pts, _ in series for _, y in pts)
    ymax = max(y for _, pts, _ in series for _, y in pts)
    if any(kind in ("bars", "sticks") for _, _, kind in series):
        ymin, ymax = min(0, ymin), max(0, ymax)
    check(all(math.isfinite(v) and abs(v) < 1e100 for v in (xmin, xmax, ymin, ymax)), "Axis range")
    dx = (xmax - xmin or 1) * (0.065 if series[0][2] == "bars" else 0.03)
    dy = (ymax - ymin or 1) * 0.065
    xmin, xmax, ymin, ymax = xmin-dx, xmax+dx, ymin-dy, ymax+dy
    check(xmax > xmin and ymax > ymin, "Rescale the data")
    X = lambda x: 100 + 668 * ((xmax-x if reverse else x-xmin) / (xmax-xmin))
    Y = lambda y: 408 - 354 * ((y-ymin) / (ymax-ymin))
    body = [label(434, 467, xlabel), label(0, 0, ylabel, extra='transform="translate(21 231) rotate(-90)"')]
    for x in ticks(xmin, xmax):
        body += [label(X(x), 432, f"{x:.6g}"), f'<path d="M{X(x):.2f} 408v6" stroke="{INK}"/>']
    for y in ticks(ymin, ymax):
        body += [label(91, Y(y)+5, f"{y:.5g}", "end"),
                 f'<path d="M100 {Y(y):.2f}h668" stroke="#dae1e7"/>']
    body += [f'<path d="M100 54v354h668" fill="none" stroke="{INK}" stroke-width="1.6"/>']
    for k, (name, pts, kind) in enumerate(series):
        color = COLORS[k % len(COLORS)]
        if name:
            left = 100 + 672 * k / len(series)
            body += [f'<path d="M{left} 25h22" stroke="{color}" stroke-width="3"/>',
                     label(left+29, 30, name[:max(9, 64//len(series))], "start")]
        if kind in ("line", "points"):
            path = " ".join(f"{X(x):.2f},{Y(y):.2f}" for x, y in reduce_line(pts))
            body.append(f'<polyline fill="none" stroke="{color}" stroke-width="2" points="{path}"/>')
        if kind in ("scatter", "points"):
            check(len(pts) <= 4000, "For more than 4,000 markers use a line")
            body.extend(f'<circle cx="{X(x):.2f}" cy="{Y(y):.2f}" r="3" fill="{color}"/>' for x, y in pts)
        if kind in ("bars", "sticks"):
            check(len(pts) <= 5000, "Too many bars")
            width = min(48, 440/len(pts)) if kind == "bars" else 1.65
            path = "".join(f"M{X(x):.2f} {Y(0):.2f}V{Y(y):.2f}" for x, y in pts)
            body.append(f'<path d="{path}" stroke-width="{width}" stroke="{color}"/>')
    return figure(body)


def render(svg):
    import resvg_py
    check(len(svg) <= 1600000, "Diagram too large")
    root = ET.fromstring(svg)
    check(root.tag.split("}")[-1] == "svg", "No SVG")
    for node in root.iter():
        check(node.tag.split("}")[-1].lower() not in
              ("image", "script", "foreignobject", "iframe", "audio", "video", "animate", "set"),
              "External or active SVG content")
        for name, value in node.attrib.items():
            key = name.split("}")[-1].lower()
            check(not key.startswith("on") and (key not in ("href", "src") or value.startswith("#")),
                  "External links are disabled")
    check(not re.search(r'@import|url\(\s*[^#]', svg, re.I), "External styles are disabled")
    rect = [float(v) for v in root.attrib["viewBox"].replace(",", " ").split()]
    check(len(rect) == 4 and min(rect[2:]) > 0 and max(rect[2:]) <= 20000, "Diagram dimensions")
    width = max(1, int(min(960, 740 * rect[2] / rect[3])))
    png = resvg_py.svg_to_bytes(svg_string=svg, width=width, background="white")
    return base64.b64encode(png).decode("ascii")


def main():
    req = json.loads(base64.b64decode(sys.stdin.buffer.readline()))
    req = {k: v or "" for k, v in req.items()}
    if req["mode"] == "probe":
        probe(req["data"])
        out = {"text": req["data"]}
    else:
        out = run(req)
        if "svg" in out:
            out["png"] = render(out["svg"])
    print(json.dumps(out, ensure_ascii=True))
