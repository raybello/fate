#!/usr/bin/env python3
"""Render the FATE-13 physics benchmark charts as static SVG (stdlib only).

Usage: plot_physics_bench.py <bench-results dir> <output img dir>

Reads rapier-macos-aarch64.json (the spec run) and every other *.json report in
the results dir, and writes:
  physics-bench-percentiles.svg  p50/p95/p99 step time per configuration
  physics-bench-timeseries.svg   step time per tick across the spec run
  physics-bench-trace.svg        top-down trace of the 30 frames
and, when jolt-macos-aarch64.json is present (FATE-14):
  physics-bench-rapier-vs-jolt.svg     step time per tick, both engines
  physics-bench-jolt-percentiles.svg   p50/p95/p99 per Jolt configuration
"""
import json, os, sys

SURFACE = "#fcfcfb"
INK = "#0b0b0b"
INK2 = "#52514e"
GRID = "#e4e3df"
S1, S2, S3 = "#2a78d6", "#eb6834", "#1baf7a"  # categorical slots 1-3 (validated set)
FONT = "font-family='system-ui,-apple-system,Segoe UI,sans-serif'"


def esc(s):
    return str(s).replace("&", "&amp;").replace("<", "&lt;")


def svg(w, h, body, title):
    return (f"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {w} {h}' width='{w}' height='{h}' {FONT} font-size='12'>"
            f"<title>{esc(title)}</title><rect width='{w}' height='{h}' fill='{SURFACE}'/>{body}</svg>\n")


def nice_max(v):
    for m in (2, 4, 5, 8, 10, 12, 15, 20, 25, 30, 40, 50, 60, 80, 100):
        if v <= m:
            return m
    return v


def percentiles(reports, out):
    rows = reports
    W, rowh, left, top = 820, 30, 190, 56
    H = top + rowh * len(rows) + 50
    xmax = nice_max(max(r["step_ms"]["p99"] for r in rows) * 1.05)
    pw = W - left - 30
    x = lambda v: left + v / xmax * pw
    b = [f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>bench.vehicles30 step time per configuration (ms, one core)</text>"]
    # legend
    lx = 16
    for name, col in (("p50", S1), ("p95", S2), ("p99", S3)):
        b.append(f"<rect x='{lx}' y='36' width='10' height='10' rx='2' fill='{col}'/><text x='{lx+14}' y='45' fill='{INK2}'>{name}</text>")
        lx += 56
    b.append(f"<text x='{lx+10}' y='45' fill='{INK2}'>dashed line: 8 ms budget</text>")
    step = 2 if xmax <= 30 else 10
    v = 0
    while v <= xmax:
        b.append(f"<line x1='{x(v):.1f}' x2='{x(v):.1f}' y1='{top-4}' y2='{H-40}' stroke='{GRID}'/>")
        b.append(f"<text x='{x(v):.1f}' y='{H-24}' text-anchor='middle' fill='{INK2}'>{v}</text>")
        v += step
    for i, r in enumerate(rows):
        y0 = top + i * rowh
        b.append(f"<text x='{left-8}' y='{y0+17}' text-anchor='end' fill='{INK}'>{esc(r['label'])}</text>")
        for k, (key, col) in enumerate((("p50", S1), ("p95", S2), ("p99", S3))):
            val = r["step_ms"][key]
            yy = y0 + 4 + k * 7
            b.append(f"<rect x='{left}' y='{yy}' width='{max(1, x(val)-left):.1f}' height='6' rx='2' fill='{col}'><title>{esc(r['label'])} {key} {val:.2f} ms</title></rect>")
        p99 = r["step_ms"]["p99"]
        b.append(f"<text x='{x(p99)+6:.1f}' y='{y0+22}' fill='{INK2}' font-size='11'>{p99:.1f}</text>")
    b.append(f"<line x1='{x(8):.1f}' x2='{x(8):.1f}' y1='{top-8}' y2='{H-40}' stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>")
    b.append(f"<text x='{(left+W)/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>step time (ms); number = p99</text>")
    open(out, "w").write(svg(W, H, "".join(b), "Step time percentiles per configuration"))


def timeseries(r, out):
    s = r["step_ms_series"]
    W, H, left, top, bot = 820, 300, 50, 40, 40
    pw, ph = W - left - 20, H - top - bot
    ymax = nice_max(max(max(s), 8) * 1.05)
    X = lambda i: left + i / (len(s) - 1) * pw
    Y = lambda v: top + ph - v / ymax * ph
    b = [f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>Step time per tick, spec run ({len(s)} ticks, {esc(r['cpu'])})</text>"]
    gs = 2 if ymax <= 20 else 5
    v = 0
    while v <= ymax:
        b.append(f"<line x1='{left}' x2='{W-20}' y1='{Y(v):.1f}' y2='{Y(v):.1f}' stroke='{GRID}'/><text x='{left-6}' y='{Y(v)+4:.1f}' text-anchor='end' fill='{INK2}'>{v}</text>")
        v += gs
    for t in range(0, len(s) + 1, 600):
        b.append(f"<text x='{X(min(t, len(s)-1)):.1f}' y='{H-bot+16}' text-anchor='middle' fill='{INK2}'>{t}</text>")
    pts = " ".join(f"{X(i):.1f},{Y(v):.1f}" for i, v in enumerate(s))
    b.append(f"<polyline points='{pts}' fill='none' stroke='{S1}' stroke-width='1.2'/>")
    b.append(f"<line x1='{left}' x2='{W-20}' y1='{Y(8):.1f}' y2='{Y(8):.1f}' stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>")
    b.append(f"<text x='{left+6}' y='{Y(8)-5:.1f}' fill='{INK}'>8 ms budget</text>")
    p = r["step_ms"]
    b.append(f"<text x='{left+6}' y='{top+4}' fill='{INK2}'>p50 {p['p50']:.2f} · p95 {p['p95']:.2f} · p99 {p['p99']:.2f} ms</text>")
    b.append(f"<text x='{left+pw/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>tick (60 Hz, 4 substeps)</text>")
    open(out, "w").write(svg(W, H, "".join(b), "Step time per tick"))


def compare(series, out):
    """series: [(label, colour, report)]"""
    W, H, left, top, bot = 820, 320, 50, 56, 40
    pw, ph = W - left - 20, H - top - bot
    n = max(len(r["step_ms_series"]) for _, _, r in series)
    ymax = nice_max(max(max(max(r["step_ms_series"]) for _, _, r in series), 8) * 1.05)
    X = lambda i: left + i / (n - 1) * pw
    Y = lambda v: top + ph - v / ymax * ph
    b = [f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>Step time per tick: Rapier vs Jolt, same scene and inputs ({n} ticks)</text>"]
    lx = 16
    for label, col, r in series:
        p = r["step_ms"]
        b.append(f"<rect x='{lx}' y='34' width='10' height='10' rx='2' fill='{col}'/><text x='{lx+14}' y='43' fill='{INK2}'>{esc(label)}: p50 {p['p50']:.2f} · p99 {p['p99']:.2f} ms</text>")
        lx += 300
    gs = 2 if ymax <= 20 else 5
    v = 0
    while v <= ymax:
        b.append(f"<line x1='{left}' x2='{W-20}' y1='{Y(v):.1f}' y2='{Y(v):.1f}' stroke='{GRID}'/><text x='{left-6}' y='{Y(v)+4:.1f}' text-anchor='end' fill='{INK2}'>{v}</text>")
        v += gs
    for t in range(0, n + 1, 600):
        b.append(f"<text x='{X(min(t, n-1)):.1f}' y='{H-bot+16}' text-anchor='middle' fill='{INK2}'>{t}</text>")
    for label, col, r in series:
        pts = " ".join(f"{X(i):.1f},{Y(v):.1f}" for i, v in enumerate(r["step_ms_series"]))
        b.append(f"<polyline points='{pts}' fill='none' stroke='{col}' stroke-width='1.2' stroke-opacity='0.85'><title>{esc(label)}</title></polyline>")
    b.append(f"<line x1='{left}' x2='{W-20}' y1='{Y(8):.1f}' y2='{Y(8):.1f}' stroke='{INK}' stroke-dasharray='4 3' stroke-width='1.5'/>")
    b.append(f"<text x='{left+6}' y='{Y(8)-5:.1f}' fill='{INK}'>8 ms budget</text>")
    b.append(f"<text x='{left+pw/2:.0f}' y='{H-6}' text-anchor='middle' fill='{INK2}'>tick (60 Hz, 4 substeps)</text>")
    open(out, "w").write(svg(W, H, "".join(b), "Rapier vs Jolt step time per tick"))


def trace(r, out):
    tr = r["trace"]
    W = H = 620
    xs = [p[2] for p in tr]; zs = [p[3] for p in tr]
    span = max(max(map(abs, xs)), max(map(abs, zs)), 40) * 1.1
    m = 30
    X = lambda v: m + (v + span) / (2 * span) * (W - 2 * m)
    Z = lambda v: m + 20 + (v + span) / (2 * span) * (H - 2 * m - 20)
    b = [f"<text x='16' y='24' font-size='15' font-weight='600' fill='{INK}'>Top-down trace of the 30 pickup frames over {r['ticks']} ticks</text>",
         f"<text x='16' y='42' fill='{INK2}'>x right, z down the page (forward is −z, up). Dot: start. ±{span:.0f} m shown; terrain is ±256 m.</text>"]
    by = {}
    for t, v, x, z in tr:
        by.setdefault(v, []).append((x, z))
    for v, ptsl in sorted(by.items()):
        pts = " ".join(f"{X(x):.1f},{Z(z):.1f}" for x, z in ptsl)
        b.append(f"<polyline points='{pts}' fill='none' stroke='{S1}' stroke-width='1.2' stroke-opacity='0.8'><title>pickup {v}</title></polyline>")
        x0, z0 = ptsl[0]
        b.append(f"<circle cx='{X(x0):.1f}' cy='{Z(z0):.1f}' r='4' fill='{S1}' stroke='{SURFACE}' stroke-width='2'/>")
    open(out, "w").write(svg(W, H, "".join(b), "Top-down trace"))


def main():
    src, dst = sys.argv[1], sys.argv[2]
    os.makedirs(dst, exist_ok=True)
    jolt_path = os.path.join(src, "jolt-macos-aarch64.json")
    if os.path.exists(jolt_path):
        reps = {}
        for f in os.listdir(src):
            if f.endswith(".json"):
                r = json.load(open(os.path.join(src, f)))
                reps[r["label"]] = r
        compare([("Rapier", S1, reps["rapier-ref"]), ("Jolt", S2, reps["jolt-spec-run1"])],
                os.path.join(dst, "physics-bench-rapier-vs-jolt.svg"))
        order = ["rapier-ref", "jolt-spec-run1", "jolt-v4p1", "jolt-v2p1", "jolt-v1p1",
                 "jolt-substeps1", "jolt-substeps2", "jolt-substeps6", "jolt-hub1",
                 "jolt-diag-ballwheels", "jolt-diag-nocargo"]
        percentiles([reps[k] for k in order if k in reps],
                    os.path.join(dst, "physics-bench-jolt-percentiles.svg"))
    rapier_path = os.path.join(src, "rapier-macos-aarch64.json")
    if not os.path.exists(rapier_path):
        return
    spec = json.load(open(rapier_path))
    order = ["spec-run1", "multibody", "substeps2", "substeps6", "internal", "iters2", "hub1", "hub8",
             "diag-ballwheels", "diag-nocargo", "diag-heightfield"]
    reps = {}
    for f in os.listdir(src):
        if f.endswith(".json"):
            r = json.load(open(os.path.join(src, f)))
            reps[r["label"]] = r
    rows = [reps[k] for k in order if k in reps]
    percentiles(rows, os.path.join(dst, "physics-bench-percentiles.svg"))
    timeseries(spec, os.path.join(dst, "physics-bench-timeseries.svg"))
    trace(spec, os.path.join(dst, "physics-bench-trace.svg"))


if __name__ == "__main__":
    main()
