#!/usr/bin/env python3
"""The CI dispatcher (FATE-159): picks a runner for each routable job.

Each routable job goes to a self-hosted pool only when that pool has a free
runner now, so a job never waits behind a busy pool while GitHub's hosted
runners sit idle. The load is read from the Actions API: every queued or
running job, in any workflow of this repository, whose labels name the pool
(`rbpc` or `fate-mac`). A pool's free slots are its runner count
(RBPC_SLOTS, MAC_SLOTS) minus that load. Jobs are then handed out in the
order of KEYS below, each to the first pool its key is listed for that still
has a free slot, otherwise to its hosted runner.

Inputs (environment):
  JOBS         the job names to route, comma-separated, in priority order
               (a name's key is the name without a trailing "-<n>", so
               "shard-2" is listed in the variables as "shard")
  SAME_REPO    "true" for this repository's own code (push, schedule, manual,
               or a pull request from a branch of this repository)
  USE_RBPC, RBPC_JOBS, RBPC_SLOTS, USE_MAC, MAC_JOBS, MAC_SLOTS
               the repository variables (docs/guides/ci.md, "Runners")
  GH_TOKEN, GITHUB_REPOSITORY, GITHUB_API_URL, GITHUB_RUN_ID
  HOSTED       optional JSON object, job name -> hosted runner (default
               ubuntu-latest)

Output: one line, `runners=<JSON object>`, job name -> runs-on value (a
label list for a self-hosted pool, a runner name for a hosted one), appended
to $GITHUB_OUTPUT, and a table in $GITHUB_STEP_SUMMARY.

Any failure to read the load sends every job to its hosted runner: a broken
dispatcher costs speed, never a stuck run.
"""

import json
import os
import sys
import urllib.request

POOLS = {
    # name: (labels, label that identifies it, use variable, jobs variable,
    #        slots variable, default slots)
    "rbpc": (["self-hosted", "linux", "x64", "rbpc"], "rbpc", "USE_RBPC", "RBPC_JOBS", "RBPC_SLOTS", 2),
    "mac": (["self-hosted", "macOS", "ARM64", "fate-mac"], "fate-mac", "USE_MAC", "MAC_JOBS", "MAC_SLOTS", 3),
}
# The order pools are tried in, for a key listed for both (as before
# FATE-159: RBPC first).
POOL_ORDER = ["rbpc", "mac"]


def api(path):
    url = os.environ.get("GITHUB_API_URL", "https://api.github.com") + path
    req = urllib.request.Request(url)
    req.add_header("Accept", "application/vnd.github+json")
    req.add_header("Authorization", "Bearer " + os.environ["GH_TOKEN"])
    req.add_header("X-GitHub-Api-Version", "2022-11-28")
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)


def pool_load(repo, own_run):
    """Queued and running jobs per pool label, across the repository."""
    load = {POOLS[p][1]: 0 for p in POOLS}
    runs = []
    for status in ("in_progress", "queued"):
        runs += api(f"/repos/{repo}/actions/runs?status={status}&per_page=100")["workflow_runs"]
    seen = set()
    for run in runs:
        if run["id"] in seen or str(run["id"]) == own_run:
            continue
        seen.add(run["id"])
        jobs = api(f"/repos/{repo}/actions/runs/{run['id']}/jobs?filter=latest&per_page=100")["jobs"]
        for job in jobs:
            if job["status"] not in ("queued", "in_progress", "waiting", "pending"):
                continue
            labels = set(job.get("labels") or [])
            for label in load:
                if label in labels:
                    load[label] += 1
    return load


def key_of(name):
    head, _, tail = name.rpartition("-")
    return head if head and tail.isdigit() else name


def main():
    env = os.environ
    jobs = [j for j in env.get("JOBS", "").split(",") if j]
    hosted = json.loads(env.get("HOSTED") or "{}")
    choice = {j: hosted.get(j, "ubuntu-latest") for j in jobs}
    why = {j: "hosted" for j in jobs}

    enabled = {}
    for p, (_, _, use, keys, slots, default) in POOLS.items():
        listed = set(k for k in env.get(keys, "").split(",") if k)
        on = env.get("SAME_REPO") == "true" and env.get(use) == "true" and listed
        try:
            n = int(env.get(slots) or default)
        except ValueError:
            n = default
        enabled[p] = (listed, n) if on else (set(), 0)

    load = None
    if any(n for _, n in enabled.values()):
        try:
            load = pool_load(env["GITHUB_REPOSITORY"], env.get("GITHUB_RUN_ID", ""))
        except Exception as e:  # noqa: BLE001 (any API failure: all hosted)
            print(f"::warning::dispatcher: could not read the runner load ({e}); every job runs on GitHub's runners")
            enabled = {p: (set(), 0) for p in enabled}

    free = {}
    for p in POOLS:
        listed, n = enabled[p]
        busy = load[POOLS[p][1]] if load else 0
        free[p] = max(0, n - busy)
        print(f"{p}: {n} runners, {busy} jobs queued or running, {free[p]} free; keys {sorted(listed) or 'none'}")

    for j in jobs:
        for p in POOL_ORDER:
            listed, _ = enabled[p]
            if key_of(j) in listed and free[p] > 0:
                free[p] -= 1
                choice[j] = POOLS[p][0]
                why[j] = p
                break
        else:
            if any(key_of(j) in enabled[p][0] for p in POOLS):
                why[j] = "hosted (pool busy)"

    out = json.dumps(choice, separators=(",", ":"))
    print(f"runners={out}")
    if env.get("GITHUB_OUTPUT"):
        with open(env["GITHUB_OUTPUT"], "a") as f:
            f.write(f"runners={out}\n")
    if env.get("GITHUB_STEP_SUMMARY"):
        with open(env["GITHUB_STEP_SUMMARY"], "a") as f:
            f.write("### Runners (FATE-159 dispatcher)\n\n| Job | Runner | Why |\n| --- | --- | --- |\n")
            for j in jobs:
                r = choice[j]
                f.write(f"| `{j}` | `{','.join(r) if isinstance(r, list) else r}` | {why[j]} |\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
