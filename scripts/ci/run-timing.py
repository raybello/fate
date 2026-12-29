#!/usr/bin/env python3
"""Timing of CI runs (FATE-159): wall time, queue time and runner-minutes.

Usage: scripts/ci/run-timing.py <run id> [<run id> ...]   (needs gh, logged in)

For each run: the wall time (the run's first job created to its last job
completed), the longest job (start to end, without its queue), the longest
queue, and the runner-minutes on GitHub's hosted runners and on each
self-hosted pool. Then one line per job. Jobs that never started (skipped,
or cancelled while queued) count nothing.
"""

import json
import subprocess
import sys
from datetime import datetime


def ts(s):
    return datetime.fromisoformat(s.replace("Z", "+00:00")) if s else None


def jobs(run, repo):
    out = subprocess.run(
        ["gh", "api", "--paginate", f"repos/{repo}/actions/runs/{run}/jobs?per_page=100&filter=latest", "-q", ".jobs[]"],
        check=True, capture_output=True, text=True,
    ).stdout
    return [json.loads(line) for line in out.splitlines() if line.strip()]


def pool(job):
    labels = set(job.get("labels") or [])
    if "rbpc" in labels:
        return "rbpc"
    if "fate-mac" in labels:
        return "mac"
    return "hosted"


def main(argv):
    repo = "raybello/fate"
    for run in argv[1:]:
        js = [j for j in jobs(run, repo) if j.get("started_at") and j.get("completed_at")]
        if not js:
            print(f"run {run}: no finished jobs")
            continue
        start = min(ts(j["created_at"]) for j in js)
        end = max(ts(j["completed_at"]) for j in js)
        minutes = {"hosted": 0.0, "rbpc": 0.0, "mac": 0.0}
        rows = []
        for j in js:
            run_s = (ts(j["completed_at"]) - ts(j["started_at"])).total_seconds()
            queue_s = (ts(j["started_at"]) - ts(j["created_at"])).total_seconds()
            minutes[pool(j)] += run_s / 60
            rows.append((j["name"], pool(j), j.get("runner_name") or "", queue_s / 60, run_s / 60,
                         (ts(j["completed_at"]) - start).total_seconds() / 60, j.get("conclusion")))
        longest = max(rows, key=lambda r: r[4])
        queued = max(rows, key=lambda r: r[3])
        print(f"run {run}: wall {(end - start).total_seconds() / 60:.1f} min; "
              f"longest job {longest[0]} {longest[4]:.1f} min; longest queue {queued[0]} {queued[3]:.1f} min; "
              f"runner-minutes hosted {minutes['hosted']:.1f}, rbpc {minutes['rbpc']:.1f}, mac {minutes['mac']:.1f}")
        for r in sorted(rows, key=lambda r: r[5]):
            print(f"  {r[0]:<28} {r[1]:<6} {r[2]:<26} queue {r[3]:5.1f}  run {r[4]:5.1f}  done at {r[5]:5.1f}  {r[6]}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
