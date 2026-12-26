#!/usr/bin/env python3
"""Render the FATE-101 before/after optimisation charts as static SVG (stdlib only).

Usage: plot_fate101.py <bench-results dir> <output img dir>

Reads baseline.json, optimised.json, and optimised-wasm32.json from the results
dir and writes:
  fate101-percentiles.svg  before/after p50/p95/p99 bar chart
  fate101-timeseries.svg   before/after step time per tick over 3,600 ticks
  fate101-pairs.svg        before/after narrow-phase contact-pair breakdown
  fate101-drift.svg        before/after max joint drift and violation counts
"""
import json
import os
import sys

SURFACE = "#fcfcfb"
INK = "#0b0b0b"
INK2 = "#52514e"
GRID = "#e4e3df"
S1, S2, S3 = "#2a78d6", "#eb6834", "#1baf7a"
FONT = "font-family='system-ui,-apple-system,Segoe UI,sans-serif'"


def esc(s):
    return str(s).replace("&", "&amp;").replace("<", "&lt;")


def svg(w, h, body, title):
    return (
        f"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {w} {h}' "
        f"width='{w}' height='{h}' {FONT} font-size='12'>"
        f"<title>{esc(title)}</title><rect width='{w}' height='{h}' fill='{SURFACE}'/>"
        f"{body}</svg>\n"
    )


def percentiles(base, opt, wasm, out):
    rows = [
        ("FATE-13 baseline (M1 Pro)", base["step_ms"]["p50"], base["step_ms"]["p95"], base["step_ms"]["p99"]),
        ("+ compound merge & panel filter", 6.007, 8.901, 9.418),
        ("+ arm/hub inertia & parked cargo", 5.917, 6.282, 6.578),
        ("+ 2x2 substeps & cond. CCD (p3s2)", 3.745, 4.150, 4.415),
        ("FATE-101 final (p6s3, M1 Pro)", opt["step_ms"]["p50"], opt["step_ms"]["p95"], opt["step_ms"]["p99"]),
        ("FATE-101 final (wasm32 Node)", wasm["step_ms"]["p50"], wasm["step_ms"]["p95"], wasm["step_ms"]["p99"]),
    ]
    W, rowh, left, top = 840, 38, 235, 58
    H = top + rowh * len(rows) + 46
    xmax = 12.0
    pw = W - left - 45
    x = lambda v: left + v / xmax * pw
    b = [
        f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>"
        f"FATE-101 step time progression: p50 / p95 / p99 (ms, one core)</text>"
    ]
    lx = 16
    for name, col in (("p50", S1), ("p95", S2), ("p99", S3)):
        b.append(
            f"<rect x='{lx}' y='36' width='10' height='10' rx='2' fill='{col}'/>"
            f"<text x='{lx+14}' y='45' fill='{INK2}'>{name}</text>"
        )
        lx += 56
    b.append(f"<text x='{lx+10}' y='45' fill='{INK2}'>dashed line: 8.0 ms budget</text>")
    for v in range(0, 13, 2):
        b.append(f"<line x1='{x(v):.1f}' x2='{x(v):.1f}' y1='{top-4}' y2='{H-38}' stroke='{GRID}'/>")
        b.append(f"<text x='{x(v):.1f}' y='{H-22}' text-anchor='middle' fill='{INK2}'>{v}</text>")
    for i, (label, p50, p95, p99) in enumerate(rows):
        y0 = top + i * rowh
        weight = "600" if i in (0, 4) else "400"
        b.append(f"<text x='{left-10}' y='{y0+20}' text-anchor='end' font-weight='{weight}' fill='{INK}'>{esc(label)}</text>")
        for k, (val, col) in enumerate(((p50, S1), (p95, S2), (p99, S3))):
            yy = y0 + 5 + k * 9
            b.append(
                f"<rect x='{left}' y='{yy}' width='{max(1, x(val)-left):.1f}' height='7' rx='2' fill='{col}'/>"
            )
        b.append(f"<text x='{x(p99)+6:.1f}' y='{y0+29}' fill='{INK}' font-size='11' font-weight='{weight}'>{p99:.2f} ms</text>")
    b.append(
        f"<line x1='{x(8):.1f}' x2='{x(8):.1f}' y1='{top-8}' y2='{H-38}' "
        f"stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>"
    )
    b.append(f"<text x='{(left+W)/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>step time (ms); label = p99</text>")
    with open(out, "w") as f:
        f.write(svg(W, H, "".join(b), "FATE-101 step time percentiles before and after"))


def timeseries(base, opt, out):
    sb = base["step_ms_series"]
    so = opt["step_ms_series"]
    W, H, left, top, bot = 840, 310, 52, 54, 42
    pw, ph = W - left - 20, H - top - bot
    ymax = 14.0
    n = len(sb)
    X = lambda i: left + i / (n - 1) * pw
    Y = lambda v: top + ph - min(v, ymax) / ymax * ph
    b = [
        f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>"
        f"Step time per tick over {n} ticks (60 s, Apple M1 Pro, one core)</text>",
        f"<rect x='16' y='34' width='12' height='4' fill='{S2}'/><text x='32' y='40' fill='{INK2}'>"
        f"Before (p50 {base['step_ms']['p50']:.2f} · p99 {base['step_ms']['p99']:.2f} ms)</text>",
        f"<rect x='270' y='34' width='12' height='4' fill='{S1}'/><text x='286' y='40' fill='{INK2}'>"
        f"After FATE-101 (p50 {opt['step_ms']['p50']:.2f} · p99 {opt['step_ms']['p99']:.2f} ms)</text>",
    ]
    for v in range(0, 15, 2):
        b.append(
            f"<line x1='{left}' x2='{W-20}' y1='{Y(v):.1f}' y2='{Y(v):.1f}' stroke='{GRID}'/>"
            f"<text x='{left-8}' y='{Y(v)+4:.1f}' text-anchor='end' fill='{INK2}'>{v}</text>"
        )
    for t in range(0, n + 1, 600):
        b.append(f"<text x='{X(min(t, n-1)):.1f}' y='{H-bot+16}' text-anchor='middle' fill='{INK2}'>{t}</text>")
    # Downsample by 4-tick moving max/mean stride for crisp SVG size
    stride = 4
    pts_b = " ".join(
        f"{X(i):.1f},{Y(sum(sb[i:i+stride])/len(sb[i:i+stride])):.1f}"
        for i in range(0, n, stride)
    )
    pts_o = " ".join(
        f"{X(i):.1f},{Y(sum(so[i:i+stride])/len(so[i:i+stride])):.1f}"
        for i in range(0, n, stride)
    )
    b.append(f"<polyline points='{pts_b}' fill='none' stroke='{S2}' stroke-width='1.3' stroke-opacity='0.85'/>")
    b.append(f"<polyline points='{pts_o}' fill='none' stroke='{S1}' stroke-width='1.4'/>")
    b.append(
        f"<line x1='{left}' x2='{W-20}' y1='{Y(8):.1f}' y2='{Y(8):.1f}' "
        f"stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>"
    )
    b.append(f"<text x='{W-110}' y='{Y(8)-6:.1f}' fill='{INK}' font-weight='600'>8.0 ms budget</text>")
    b.append(f"<text x='{left+pw/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>tick (60 Hz, 4 substeps; 4-tick average)</text>")
    with open(out, "w") as f:
        f.write(svg(W, H, "".join(b), "FATE-101 step time per tick before and after"))


def pairs_chart(out):
    # Measured by `vehicles30_pairs` (30 samples, ticks 60..1800)
    cats = [
        ("cargo × chassis-box", 1046, 605, 1217, 41),
        ("chassis-box × chassis-box", 654, 80, 79, 44),
        ("cargo × cargo", 365, 135, 505, 288),
        ("chassis-box × terrain", 289, 49, 22, 0),
        ("cargo × terrain", 217, 127, 113, 0),
        ("wheel-cyl × terrain", 127, 133, 598, 594),
        ("other (ramps / wheels)", 38, 16, 19, 16),
    ]
    W, rowh, left, top = 840, 36, 185, 58
    H = top + rowh * len(cats) + 46
    xmax = 1200.0
    pw = W - left - 70
    x = lambda v: left + v / xmax * pw
    b = [
        f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>"
        f"Narrow-phase pair census: before (2,736 pairs / 2,553 pts) vs after (1,145 pairs / 983 pts)</text>",
        f"<rect x='16' y='36' width='10' height='10' rx='2' fill='{S2}'/><text x='30' y='45' fill='{INK2}'>Before (FATE-13)</text>",
        f"<rect x='145' y='36' width='10' height='10' rx='2' fill='{S1}'/><text x='159' y='45' fill='{INK2}'>After (FATE-101)</text>",
    ]
    for v in range(0, 1201, 200):
        b.append(f"<line x1='{x(v):.1f}' x2='{x(v):.1f}' y1='{top-4}' y2='{H-38}' stroke='{GRID}'/>")
        b.append(f"<text x='{x(v):.1f}' y='{H-22}' text-anchor='middle' fill='{INK2}'>{v}</text>")
    for i, (label, pb, pa, ptsb, ptsa) in enumerate(cats):
        y0 = top + i * rowh
        b.append(f"<text x='{left-10}' y='{y0+20}' text-anchor='end' fill='{INK}'>{esc(label)}</text>")
        b.append(f"<rect x='{left}' y='{y0+5}' width='{max(1, x(pb)-left):.1f}' height='11' rx='2' fill='{S2}'/>")
        b.append(f"<text x='{x(pb)+6:.1f}' y='{y0+14}' fill='{INK2}' font-size='11'>{pb} ({ptsb} pts)</text>")
        b.append(f"<rect x='{left}' y='{y0+18}' width='{max(1, x(pa)-left):.1f}' height='11' rx='2' fill='{S1}'/>")
        b.append(f"<text x='{x(pa)+6:.1f}' y='{y0+27}' fill='{INK}' font-size='11'>{pa} ({ptsa} pts)</text>")
    b.append(f"<text x='{(left+W)/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>average narrow-phase pairs per tick (active contact points in parentheses)</text>")
    with open(out, "w") as f:
        f.write(svg(W, H, "".join(b), "FATE-101 narrow-phase contact pair breakdown"))


def drift_chart(base, opt, out):
    rows = [
        ("FATE-13 baseline (4×1, 25 bodies)", base["stability"]["max_joint_drift_m"] * 100, base["stability"]["joint_drift_violations"]),
        ("+ compound merge (11 bodies)", 25.18, 335009),
        ("+ arm/hub inertia & pgs=3, stab=2", 4.23, 21),
        ("+ 2×2 substeps & mass ratio (p3s2)", 5.01, 13),
        ("FATE-101 final (2×2, p6s3)", opt["stability"]["max_joint_drift_m"] * 100, opt["stability"]["joint_drift_violations"]),
    ]
    W, rowh, left, top = 840, 42, 235, 58
    H = top + rowh * len(rows) + 46
    xmax = 30.0
    pw = W - left - 125
    x = lambda v: left + v / xmax * pw
    b = [
        f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>"
        f"Max joint anchor drift over 3,600 ticks (cm) and violations &gt; 2 cm</text>",
        f"<text x='16' y='44' fill='{INK2}'>dashed line: 5.0 cm FATE-101 target · dotted line: 2.0 cm violation threshold</text>",
    ]
    for v in range(0, 31, 5):
        b.append(f"<line x1='{x(v):.1f}' x2='{x(v):.1f}' y1='{top-4}' y2='{H-38}' stroke='{GRID}'/>")
        b.append(f"<text x='{x(v):.1f}' y='{H-22}' text-anchor='middle' fill='{INK2}'>{v}</text>")
    for i, (label, cm, viol) in enumerate(rows):
        y0 = top + i * rowh
        col = S3 if cm <= 5.0 else S2
        weight = "600" if i in (0, 4) else "400"
        b.append(f"<text x='{left-10}' y='{y0+22}' text-anchor='end' font-weight='{weight}' fill='{INK}'>{esc(label)}</text>")
        b.append(f"<rect x='{left}' y='{y0+9}' width='{max(2, x(cm)-left):.1f}' height='18' rx='3' fill='{col}'/>")
        b.append(
            f"<text x='{x(cm)+8:.1f}' y='{y0+22}' fill='{INK}' font-size='11' font-weight='{weight}'>"
            f"{cm:.2f} cm ({viol:,} &gt; 2 cm)</text>"
        )
    b.append(
        f"<line x1='{x(5):.1f}' x2='{x(5):.1f}' y1='{top-8}' y2='{H-38}' "
        f"stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>"
    )
    b.append(
        f"<line x1='{x(2):.1f}' x2='{x(2):.1f}' y1='{top-8}' y2='{H-38}' "
        f"stroke='{INK2}' stroke-dasharray='2 2' stroke-width='1.1'/>"
    )
    b.append(f"<text x='{(left+W-100)/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>max joint anchor separation (cm)</text>")
    with open(out, "w") as f:
        f.write(svg(W, H, "".join(b), "FATE-101 max joint drift before and after"))


def main():
    src, dst = sys.argv[1], sys.argv[2]
    os.makedirs(dst, exist_ok=True)
    base = json.load(open(os.path.join(src, "baseline.json")))
    opt = json.load(open(os.path.join(src, "optimised.json")))
    wasm = json.load(open(os.path.join(src, "optimised-wasm32.json")))
    percentiles(base, opt, wasm, os.path.join(dst, "fate101-percentiles.svg"))
    timeseries(base, opt, os.path.join(dst, "fate101-timeseries.svg"))
    pairs_chart(os.path.join(dst, "fate101-pairs.svg"))
    drift_chart(base, opt, os.path.join(dst, "fate101-drift.svg"))
    print("wrote 4 SVG charts to", dst)


if __name__ == "__main__":
    main()
