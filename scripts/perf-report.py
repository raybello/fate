#!/usr/bin/env python3
"""The frame profiler's report (FATE-131).

Reads the JSON that `fate-client-native --perf-capture <dir>` writes (one
`<scene>.json` of per-frame rows, and `index.json`) and writes a markdown
report with Vega-Lite charts: the frame-time distribution, a spike timeline
and the per-system cost, plus every frame over budget with its causes.

    python3 scripts/perf-report.py <capture-dir> <out.md> [--title T]
        [--before <capture-dir>] [--png <img-dir>]

With --before, the charts compare the two captures (before and after).
With --png, each chart is also written as a PNG (needs the
`vl-convert-python` package), for PR descriptions.

A frame's cost is the larger of its CPU time (everything on the main
thread: the sim, the client's frame and the render encode) and its GPU
time: a presented frame overlaps the two. Standard library only, apart from
the optional PNG step.
"""

import argparse
import json
import math
import os
import sys
from collections import defaultdict

BUDGET = 1000.0 / 60.0
HITCH = 33.3


def load(d):
    idx = json.load(open(os.path.join(d, "index.json")))
    scenes = []
    for s in idx:
        rows = [json.loads(l) for l in open(os.path.join(d, s["name"] + ".json")) if l.strip()]
        scenes.append((s, rows))
    return scenes


def cost(r):
    return max(r["cpu_ms"], r["gpu_ms"])


def pct(v, q):
    if not v:
        return 0.0
    v = sorted(v)
    k = (len(v) - 1) * q / 100.0
    lo, hi = math.floor(k), math.ceil(k)
    return v[lo] + (v[hi] - v[lo]) * (k - lo)


def leaves(r):
    """Leaf costs on the main thread: systems, the client's frame phases
    (the sim phase less its systems) and the render encode."""
    sp = r["spans"]
    out = {}
    sys_total = 0.0
    for k, v in sp.items():
        if k.startswith("sys "):
            out[k[4:]] = v
            sys_total += v
    for k, v in sp.items():
        if k.startswith("client ") and k != "client sim":
            out[k] = v
    if "client sim" in sp:
        out["sim (outside systems)"] = max(0.0, sp["client sim"] - sys_total)
    if "render encode+submit" in sp:
        out["render encode+submit"] = sp["render encode+submit"]
    return out


WARM = 30  # frames skipped as load (shader compiles, first uploads)


def steady(rows):
    return rows[WARM:]


def summary(s, rows):
    st = steady(rows)
    c = [cost(r) for r in st]
    cpu = [r["cpu_ms"] for r in st]
    gpu = [r["gpu_ms"] for r in st]
    return {
        "scene": s["name"],
        "frames": len(st),
        "p50": pct(c, 50),
        "p99": pct(c, 99),
        "p999": pct(c, 99.9),
        "max": max(c) if c else 0,
        "over16": sum(1 for x in c if x > BUDGET),
        "over33": sum(1 for x in c if x > HITCH),
        "cpu_p50": pct(cpu, 50),
        "cpu_p99": pct(cpu, 99),
        "gpu_p50": pct(gpu, 50),
        "gpu_p99": pct(gpu, 99),
        "first": max((cost(r) for r in rows[:WARM]), default=0),
        "load_ms": s.get("load_ms", 0),
        # Web runs: frames whose interval missed a vsync (over 25 ms).
        "missed": sum(1 for r in st if r.get("interval_ms", 0) > 25.0),
        "int_p99": pct([r.get("interval_ms", 0) for r in st], 99),
    }


def vl(spec):
    return "```vegalite\n" + json.dumps(spec, separators=(",", ":")) + "\n```\n"


def hist_spec(sets, title):
    vals = []
    for label, scenes in sets:
        for s, rows in scenes:
            counts = defaultdict(int)
            for r in steady(rows):
                b = min(math.floor(cost(r) * 2) / 2, 40.0)
                counts[b] += 1
            n = max(1, len(steady(rows)))
            for b, k in sorted(counts.items()):
                v = {"scene": s["name"], "ms": b, "share": round(k / n, 4)}
                if len(sets) > 1:
                    v["run"] = label
                vals.append(v)
    enc = {
        "x": {"field": "ms", "type": "quantitative", "title": "frame time, ms (0.5 ms bins, 40+ in the last)", "scale": {"domain": [0, 40]}},
        "y": {"field": "share", "type": "quantitative", "title": "share of frames", "axis": {"format": "%"}},
    }
    if len(sets) > 1:
        enc["color"] = {"field": "run", "type": "nominal", "title": None}
    return {
        "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
        "title": title,
        "data": {"values": vals},
        "facet": {"field": "scene", "type": "nominal", "title": None},
        "columns": 4,
        "spec": {
            "width": 170,
            "height": 110,
            "layer": [
                {"mark": {"type": "bar", "opacity": 0.75, "width": 3}, "encoding": enc},
                {"mark": {"type": "rule", "strokeDash": [4, 3], "color": "#d33"}, "encoding": {"x": {"datum": BUDGET}}},
            ],
        },
        "resolve": {"scale": {"y": "independent"}},
    }


def timeline_spec(sets, title):
    vals = []
    for label, scenes in sets:
        for s, rows in scenes:
            # About 300 points a scene: the worst frame of each bucket.
            bucket = max(10, len(rows) // (200 if len(sets) == 1 else 120))
            for i in range(0, len(rows), bucket):
                chunk = rows[i : i + bucket]
                worst = max(chunk, key=cost)
                v = {"scene": s["name"], "t": round(i / 60.0, 1), "ms": max(1.0, round(cost(worst), 1))}
                if len(sets) > 1:
                    v["run"] = label
                vals.append(v)
    enc = {
        "x": {"field": "t", "type": "quantitative", "title": "play time, s"},
        "y": {"field": "ms", "type": "quantitative", "title": "worst frame in the bucket, ms", "scale": {"type": "log", "domain": [1, 2000], "clamp": True}, "axis": {"values": [1, 4, 16.7, 33, 100, 500, 2000]}},
    }
    if len(sets) > 1:
        enc["color"] = {"field": "run", "type": "nominal", "title": None}
    return {
        "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
        "title": title,
        "data": {"values": vals},
        "facet": {"field": "scene", "type": "nominal", "title": None},
        "columns": 2,
        "spec": {
            "width": 380,
            "height": 110,
            "layer": [
                {"mark": {"type": "line", "strokeWidth": 1}, "encoding": enc},
                {"mark": {"type": "rule", "strokeDash": [4, 3], "color": "#d33"}, "encoding": {"y": {"datum": BUDGET}}},
            ],
        },
        "resolve": {"scale": {"x": "independent"}},
    }


def system_costs(scenes):
    """Per scene: mean ms per frame and the mean in spike frames, by leaf."""
    out = {}
    for s, rows in scenes:
        st = steady(rows)
        tot = defaultdict(float)
        spike = defaultdict(float)
        nspike = 0
        for r in st:
            lv = leaves(r)
            for k, v in lv.items():
                tot[k] += v
            if cost(r) > BUDGET:
                nspike += 1
                for k, v in lv.items():
                    spike[k] += v
        n = max(1, len(st))
        out[s["name"]] = (
            {k: v / n for k, v in tot.items()},
            {k: v / nspike for k, v in spike.items()} if nspike else {},
            nspike,
        )
    return out


def inner_costs(scenes):
    """Spans that are neither systems, client phases nor schedules."""
    out = {}
    for s, rows in scenes:
        st = steady(rows)
        tot = defaultdict(float)
        worst = defaultdict(float)
        for r in st:
            for k, v in r["spans"].items():
                if k.startswith(("sys ", "client ", "schedule ", "worker ", "gpu ")) or k in ("check_conditions", "system_commands", "render encode+submit"):
                    continue
                tot[k] += v
                worst[k] = max(worst[k], v)
        for k in tot:
            out[(s["name"], k)] = (tot[k] / max(1, len(st)), worst[k])
    return out


def gpu_passes(scenes):
    out = {}
    for s, rows in scenes:
        st = steady(rows)
        keys = sorted({k for r in st for k in r["spans"] if k.startswith("gpu ")})
        for k in keys:
            v = [r["spans"].get(k, 0.0) for r in st]
            out[(s["name"], k[4:])] = (sum(v) / max(1, len(v)), pct(v, 99))
    return out


def system_spec(costs, title, top=12):
    vals = []
    for scene, (mean, _, _) in costs.items():
        for k, v in sorted(mean.items(), key=lambda kv: -kv[1])[:top]:
            vals.append({"scene": scene, "what": k, "ms": round(v, 3)})
    return {
        "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
        "title": title,
        "data": {"values": vals},
        "facet": {"field": "scene", "type": "nominal", "title": None},
        "columns": 2,
        "spec": {
            "width": 230,
            "height": {"step": 13},
            "mark": {"type": "bar", "color": "#4c78a8"},
            "encoding": {
                "y": {"field": "what", "type": "nominal", "sort": "-x", "title": None},
                "x": {"field": "ms", "type": "quantitative", "title": "mean ms per frame"},
            },
        },
        "resolve": {"scale": {"y": "independent", "x": "independent"}},
    }


def spike_sources(scenes):
    """Every frame over budget, grouped by its largest leaf."""
    groups = defaultdict(list)
    for s, rows in scenes:
        for r in steady(rows):
            c = cost(r)
            if c <= BUDGET:
                continue
            lv = leaves(r)
            if r["gpu_ms"] > r["cpu_ms"]:
                src = "GPU"
                share = r["gpu_ms"]
            elif lv:
                src, share = max(lv.items(), key=lambda kv: kv[1])
            else:
                src, share = "unattributed", c
            groups[src].append((s["name"], r["frame"], r["tick"], c, share, sorted(lv.items(), key=lambda kv: -kv[1])[:3]))
    return groups


def table(head, rows):
    out = "| " + " | ".join(head) + " |\n| " + " | ".join("---" for _ in head) + " |\n"
    for r in rows:
        out += "| " + " | ".join(str(x) for x in r) + " |\n"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("capture")
    ap.add_argument("out")
    ap.add_argument("--title", default="Frame profile")
    ap.add_argument("--before")
    ap.add_argument("--png")
    a = ap.parse_args()
    after = load(a.capture)
    sets = [("after", after)]
    if a.before:
        sets = [("before", load(a.before)), ("after", after)]
    idx = [s for s, _ in after]
    md = []
    md.append(f"## Summary\n\n")
    web = any("interval_ms" in r for _, rows in after for r in rows[:1])
    head = ["Scene", "Frames", "p50 ms", "p99 ms", "p99.9 ms", "Worst ms", "> 16.7 ms", "> 33 ms", "CPU p99", "GPU p99", "Load ms"]
    if web:
        head = head[:8] + ["Interval p99", "Missed vsync", "Load ms"]
    for label, scenes in sets:
        if len(sets) > 1:
            md.append(f"**{label.capitalize()}**\n\n")
        rows = []
        for s, r in scenes:
            m = summary(s, r)
            row = [m["scene"], m["frames"], f"{m['p50']:.2f}", f"{m['p99']:.2f}", f"{m['p999']:.2f}", f"{m['max']:.1f}", m["over16"], m["over33"], f"{m['cpu_p99']:.2f}", f"{m['gpu_p99']:.2f}", f"{m['load_ms']:.0f}"]
            if web:
                row = row[:8] + [f"{m['int_p99']:.1f}", m["missed"], f"{m['load_ms']:.0f}"]
            rows.append(row)
        md.append(table(head, rows) + "\n")
    specs = [
        ("distribution", hist_spec(sets, "Frame-time distribution (steady play)")),
        ("timeline", timeline_spec(sets, "Spike timeline")),
        ("systems", system_spec(system_costs(after), "Per-system cost (mean per frame, main thread)")),
    ]
    specs = [(n, sp) for n, sp in specs if sp["data"]["values"]]
    md.append("## Charts\n\n")
    for name, sp in specs:
        md.append(vl(sp) + "\n")
    costs = system_costs(after)
    inner = inner_costs(after)
    if inner:
        md.append("## Inside the systems\n\nSpans inside systems (already counted in their system above): the mean and the worst frame, ms.\n\n")
        rows = [[f"`{k}`", s, f"{m:.3f}", f"{w:.1f}"] for (s, k), (m, w) in sorted(inner.items(), key=lambda kv: -kv[1][1])[:30]]
        md.append(table(["Span", "Scene", "Mean ms", "Worst ms"], rows) + "\n")
    md.append("## Where the time goes\n\nThe largest main-thread costs per scene: the mean over every steady frame, and the mean over the frames above 16.7 ms.\n\n")
    for scene, (mean, spike, n) in costs.items():
        rows = []
        for k, v in sorted(mean.items(), key=lambda kv: -kv[1])[:10]:
            rows.append([f"`{k}`", f"{v:.3f}", f"{spike.get(k, 0):.3f}" if n else "–"])
        md.append(f"**{scene}** ({n} frames over budget)\n\n" + table(["What", "Mean ms", "Mean ms in spikes"], rows) + "\n")
    gpu = gpu_passes(after)
    if gpu:
        md.append("## GPU passes\n\nEach pass's GPU time (timestamp queries): the mean over steady frames and the p99, ms.\n\n")
        rows = [[s, f"`{k}`", f"{m:.2f}", f"{p:.2f}"] for (s, k), (m, p) in sorted(gpu.items(), key=lambda kv: (kv[0][0], -kv[1][0]))]
        md.append(table(["Scene", "Pass", "Mean ms", "p99 ms"], rows) + "\n")
    groups = spike_sources(after)
    md.append("## Spike sources\n\nEvery steady frame above 16.7 ms, grouped by its largest cost.\n\n")
    rows = []
    for src, fr in sorted(groups.items(), key=lambda kv: -len(kv[1])):
        scenes = sorted({f[0] for f in fr})
        worst = max(fr, key=lambda f: f[3])
        rows.append([f"`{src}`", len(fr), ", ".join(scenes), f"{sum(f[4] for f in fr) / len(fr):.1f}", f"{worst[3]:.1f} ({worst[0]} frame {worst[1]})"])
    md.append(table(["Largest cost", "Frames", "Scenes", "Its mean ms", "Worst frame ms"], rows) + "\n")
    md.append("<details><summary>Every frame over budget</summary>\n\n")
    rows = []
    for src, fr in groups.items():
        for f in sorted(fr, key=lambda f: -f[3])[:40]:
            rows.append([f[0], f[1], f[2], f"{f[3]:.1f}", "; ".join(f"{k} {v:.1f}" for k, v in f[5])])
    rows.sort(key=lambda r: -float(r[3]))
    md.append(table(["Scene", "Frame", "Tick", "Cost ms", "Top three"], rows[:60]) + "\n</details>\n")
    adapter = idx[0].get("adapter", "?") if idx else "?"
    note = f"Captured with `fate-client-native --features perf --perf-capture` at 1920 × 1080, preset {idx[0].get('preset', '?') if idx else '?'}, on {adapter} ({idx[0].get('backend', '?') if idx else '?'}), {idx[0].get('threads', '?') if idx else '?'} job threads.\n\n"
    with open(a.out, "w") as f:
        f.write(f"# {a.title}\n\n" + note + "".join(md))
    if a.png:
        try:
            import vl_convert as vlc
        except ImportError:
            print("--png needs vl-convert-python", file=sys.stderr)
            return 1
        os.makedirs(a.png, exist_ok=True)
        for name, sp in specs:
            png = vlc.vegalite_to_png(vl_spec=sp, scale=1.0)
            open(os.path.join(a.png, name + ".png"), "wb").write(png)
    return 0


if __name__ == "__main__":
    sys.exit(main())
