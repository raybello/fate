#!/usr/bin/env python3
"""Balance tables of a playtest session (scripts/playtest-host.sh).

  scripts/playtest-balance.py <session folder>

Reads the servers' final reports (reports/match-*.json) and the account names
(accounts.txt), and writes players.csv, one row per player and match, and
balance.md, the tables docs/playtests/TEMPLATE.md asks for.
"""
import csv
import json
import re
import sys
from collections import defaultdict
from pathlib import Path
from statistics import mean


def names(path):
    """`id | display_name` rows, as the store's CLI prints them."""
    out = {}
    if path.exists():
        for line in path.read_text().splitlines():
            m = re.match(r'\s*(\d+)\s*\|\s*"(.*)"\s*$', line)
            if m:
                out[int(m[1])] = m[2]
    return out


def main(folder):
    who = names(folder / "accounts.txt")
    matches, skipped = [], []
    for path in sorted(folder.glob("reports/match-*.json")):
        try:
            matches.append((path.stem.removeprefix("match-"), json.loads(path.read_text())))
        except ValueError:
            skipped.append(path.name)  # stopped before the end

    rows = []
    for match, report in matches:
        for p in report.get("standings", []):
            rows.append({
                "match": match,
                "activity": report["activity"].removeprefix("activity."),
                "player": who.get(p["account"], p["account"]),
                "team": p["team"],
                "role": p["role"] or "",
                "contribution": round(p["score"]),
                "own_vehicle_wrecked": p["wrecked"],
                "stayed": p["connected"],
                "metrics": p["metrics"] or {},
            })

    # Someone who earned nothing in an activity with roles has none.
    with_roles = {r["activity"] for r in rows if r["role"]}
    for r in rows:
        if r["activity"] in with_roles:
            r["role"] = r["role"] or "none"

    fixed = [k for k in (rows[0] if rows else {}) if k != "metrics"]
    extra = sorted({k for r in rows for k in r["metrics"]})
    with open(folder / "players.csv", "w", newline="") as f:
        out = csv.writer(f)
        out.writerow(fixed + extra)
        for r in rows:
            out.writerow([r[k] for k in fixed] + [r["metrics"].get(k, "") for k in extra])

    md = ["## Matches", "", "| Match | Activity | Players | Length | Tick p99 | Over 16.67 ms | Report |",
          "| --- | --- | --- | --- | --- | --- | --- |"]
    for match, r in matches:
        s = r["ticks"] // 60
        md.append(f"| {match} | {r['activity'].removeprefix('activity.')} | {len(r.get('standings', []))} "
                  f"| {s // 60}:{s % 60:02} | {r['tick_p99_ms']} ms | {r['ticks_over_budget']} | {r['match_report']} |")
    md += ["", "Length is the server's whole run, with the lobby, the countdown and the results.", ""]

    # Each player against the mean of their own match, so long and short
    # matches count the same.
    match_mean = {m: mean(r["contribution"] for r in rows if r["match"] == m)
                  for m in {r["match"] for r in rows}}
    roles = defaultdict(list)
    for r in rows:
        if r["role"]:
            roles[r["activity"], r["role"]].append(r)
    if roles:
        md += ["## Contribution per role", "",
               "| Activity | Role | Players | Mean | Lowest | Highest | Against the match mean |",
               "| --- | --- | --- | --- | --- | --- | --- |"]
        for (activity, role), rs in sorted(roles.items()):
            c = [r["contribution"] for r in rs]
            rel = [r["contribution"] / match_mean[r["match"]] for r in rs if match_mean[r["match"]] > 0]
            md.append(f"| {activity} | {role} | {len(c)} | {mean(c):.0f} | {min(c)} | {max(c)} "
                      f"| {f'{mean(rel):.0%}' if rel else 'n/a'} |")
        md.append("")

    brawl = [r for r in rows if not r["role"]]
    if brawl:
        md += ["## Contribution per player", "",
               "Without roles, the style is what each player says they played: fill it in.", "",
               "| Match | Player | Team | Style | Contribution | Kills | Assists | Damage | Holds | Deaths |",
               "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
        for r in brawl:
            m = r["metrics"]
            cells = [f"{m[k]:.0f}" if k in m else "" for k in ("kills", "assists", "damage", "holds", "deaths")]
            player = str(r["player"]).replace("|", "\\|")
            md.append(f"| {r['match']} | {player} | {r['team']} |  | {r['contribution']} | {' | '.join(cells)} |")
        md.append("")
    if not matches:
        md += ["No match finished.", ""]
    if skipped:
        md += ["Stopped before the end, so without a report: " + ", ".join(skipped) + ".", ""]
    (folder / "balance.md").write_text("\n".join(md))
    print(f"{len(matches)} matches, {len(rows)} results: {folder}/balance.md and players.csv")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
