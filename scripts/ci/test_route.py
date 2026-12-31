#!/usr/bin/env python3
"""Tests for the CI dispatcher (scripts/ci/route.py), with the Actions API
replaced by fixtures.

    python3 -I scripts/ci/test_route.py
"""

import io
import json
import os
import sys
import unittest
from contextlib import redirect_stdout
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import route  # noqa: E402

RBPC = ["self-hosted", "linux", "x64", "rbpc"]
MAC = ["self-hosted", "macOS", "ARM64", "fate-mac"]


def runner(label, status="online"):
    return {"status": status, "labels": [{"name": "self-hosted"}, {"name": label}]}


class FakeApi:
    """The three endpoints route.py reads."""

    def __init__(self, busy=(), runners=None, runners_fail=False):
        self.busy = list(busy)  # labels of the jobs queued or running elsewhere
        self.runners = runners
        self.runners_fail = runners_fail
        self.tokens = []

    def __call__(self, path, token=None):
        self.tokens.append((path.split("?")[0], token))
        if "/actions/runners" in path:
            if self.runners_fail or self.runners is None:
                raise OSError("403 Forbidden")
            return {"runners": self.runners}
        if "/actions/runs?status=in_progress" in path:
            return {"workflow_runs": [{"id": 1}]}
        if "/actions/runs?status=queued" in path:
            return {"workflow_runs": []}
        if "/actions/runs/1/jobs" in path:
            return {"jobs": [{"status": "in_progress", "labels": ["self-hosted", b]} for b in self.busy]}
        raise AssertionError(path)


BASE = {
    "GH_TOKEN": "t",
    "GITHUB_REPOSITORY": "o/r",
    "GITHUB_RUN_ID": "99",
    "SAME_REPO": "true",
    "USE_RBPC": "true",
    "RBPC_JOBS": "lint,shard,docs",
    "RBPC_SLOTS": "2",
    "USE_MAC": "true",
    "MAC_JOBS": "shard,physics-bench",
    "MAC_SLOTS": "3",
    "JOBS": "lint,physics-bench,docs,shard-1,shard-2,shard-3,shard-4",
}


def run(env, fake):
    out = io.StringIO()
    with mock.patch.dict(os.environ, env, clear=True), mock.patch.object(route, "api", fake), redirect_stdout(out):
        route.main()
    line = [l for l in out.getvalue().splitlines() if l.startswith("runners=")][-1]
    return json.loads(line[len("runners="):]), out.getvalue()


class Route(unittest.TestCase):
    def test_slots_variables_without_a_runners_token(self):
        fake = FakeApi(busy=["rbpc"])
        got, _ = run(BASE, fake)
        # RBPC: 2 slots, 1 busy, so lint only; docs and the shards go on.
        self.assertEqual(got["lint"], RBPC)
        self.assertEqual(got["physics-bench"], MAC)
        self.assertEqual(got["docs"], "ubuntu-latest")
        self.assertEqual([got[f"shard-{i}"] for i in range(1, 5)], [MAC, MAC, "ubuntu-latest", "ubuntu-latest"])
        self.assertFalse(any("/actions/runners" in p for p, _ in fake.tokens))

    def test_runner_count_from_the_api(self):
        # RBPC_SLOTS says 2, but four RBPC runners are online; one Mac is
        # offline, so the Macs have 2 slots, not MAC_SLOTS 3.
        fake = FakeApi(runners=[runner("rbpc")] * 4 + [runner("fate-mac")] * 2 + [runner("fate-mac", "offline")])
        got, log = run({**BASE, "RUNNERS_TOKEN": "admin"}, fake)
        self.assertEqual(got["lint"], RBPC)
        self.assertEqual(got["docs"], RBPC)
        self.assertEqual(got["physics-bench"], MAC)
        self.assertEqual([got[f"shard-{i}"] for i in range(1, 5)], [RBPC, RBPC, MAC, "ubuntu-latest"])
        self.assertIn(("/repos/o/r/actions/runners", "admin"), fake.tokens)
        self.assertIn("rbpc: 4 runners", log)
        self.assertIn("mac: 2 runners", log)

    def test_a_failed_runner_listing_keeps_the_slots_variables(self):
        fake = FakeApi(runners_fail=True)
        got, log = run({**BASE, "RUNNERS_TOKEN": "admin"}, fake)
        self.assertIn("using RBPC_SLOTS and MAC_SLOTS", log)
        self.assertIn("rbpc: 2 runners", log)
        self.assertEqual([got["lint"], got["docs"], got["shard-1"]], [RBPC, RBPC, MAC])

    def test_a_fork_stays_hosted(self):
        fake = FakeApi(runners=[runner("rbpc")] * 4)
        got, _ = run({**BASE, "SAME_REPO": "false", "RUNNERS_TOKEN": "admin"}, fake)
        self.assertTrue(all(v == "ubuntu-latest" for v in got.values()))
        self.assertEqual(fake.tokens, [])

    def test_a_kill_switch_ignores_online_runners(self):
        fake = FakeApi(runners=[runner("rbpc")] * 4 + [runner("fate-mac")] * 3)
        got, _ = run({**BASE, "USE_RBPC": "false", "RUNNERS_TOKEN": "admin"}, fake)
        self.assertNotIn(RBPC, got.values())
        self.assertEqual(got["lint"], "ubuntu-latest")


if __name__ == "__main__":
    unittest.main()
