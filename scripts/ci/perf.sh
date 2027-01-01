#!/usr/bin/env bash
# The perf check (FATE-20, FATE-131; CI's perf job): the benchmark runs and
# `fate-tools perf-check` against perf-budgets.toml. Expects
# target/release/{fate-sim-run,fate-tools} built, dist/web holding the wasm
# build, mkdocs and node on PATH, and GH_TOKEN for main's baseline. Writes
# its JSON results to the workspace root.
#
# The benchmark examples run from target/release/examples when the release
# tools job built them (FATE-159: CI's perf job downloads them, so it spends
# its time measuring, not compiling); otherwise, as locally, cargo run builds
# each one first. Either way it is the same build of the same package.
set -euo pipefail

# example <package> <name> [args...]: run a release example.
example() {
  local pkg=$1 name=$2
  shift 2
  if [ -x "target/release/examples/$name" ]; then
    echo "+ target/release/examples/$name $*"
    "target/release/examples/$name" "$@"
  else
    cargo run --release -p "$pkg" --example "$name" -- "$@"
  fi
}

# Baseline from main's last successful run (optional).
run=$(gh run list -R "$GITHUB_REPOSITORY" -w CI -b main -s success -L 1 --json databaseId -q '.[0].databaseId' || true)
if [ -n "${run:-}" ]; then
  gh run download "$run" -R "$GITHUB_REPOSITORY" -n perf-result -D baseline || echo "no perf-result artefact in run $run"
fi

# Runner speed (calibration kernel; the sim budgets are scaled to the
# reference runner).
target/release/fate-tools calibrate --out calib.json

# The benchmark scenario: five runs, the budget is on the median p99.
s=bench.vehicles30
echo "scenario: $s"
target/release/fate-sim-run --scenario "$s" --ticks 600 --report json > report.json
for i in 2 3 4 5; do
  target/release/fate-sim-run --scenario "$s" --ticks 600 --report json > report-$i.json
done
cat report.json report-*.json

# Mesh benchmark, native and wasm32 under Node WASI. cargo bench runs in the
# package directory, so give an absolute path.
cargo bench -p fate-world --bench mesh -- --out "$GITHUB_WORKSPACE/mesh-native.json"
rustup target add wasm32-wasip1
cargo bench --no-run -p fate-world --bench mesh --target wasm32-wasip1
wasm=$(find target/wasm32-wasip1/release -name 'mesh-*.wasm' | head -1)
mkdir -p mesh-out
node --no-warnings crates/tools/scripts/run_wasi.mjs "$wasm" mesh-out -- --out /out/mesh-wasm.json

# Navmesh tile build, path queries, rebuilds under digging and crowds (FATE-126), native and wasm, against its own budgets.
cargo bench -p fate-world --bench nav -- --out "$GITHUB_WORKSPACE/nav-native.json"
cargo bench --no-run -p fate-world --bench nav --target wasm32-wasip1
wasm=$(find target/wasm32-wasip1/release -name 'nav-*.wasm' | head -1)
node --no-warnings crates/tools/scripts/run_wasi.mjs "$wasm" mesh-out -- --out /out/nav-wasm.json
target/release/fate-tools budget-check nav-native.json perf-budgets.toml \
  world.nav_build_ms world.nav_build_max_ms world.nav_path_ms world.nav_path_max_ms \
  world.nav_dig_max_ms world.nav_crowd24_ms world.nav_crowd200_ms
target/release/fate-tools budget-check mesh-out/nav-wasm.json perf-budgets.toml \
  world.nav_build_wasm_ms=nav_build_ms world.nav_build_max_wasm_ms=nav_build_max_ms \
  world.nav_path_wasm_ms=nav_path_ms world.nav_path_max_wasm_ms=nav_path_max_ms \
  world.nav_dig_max_wasm_ms=nav_dig_max_ms world.nav_crowd24_wasm_ms=nav_crowd24_ms \
  world.nav_crowd200_wasm_ms=nav_crowd200_ms

# Terrain edit benchmark (collider work, dig spike, real-time job wait).
example fate-game dig_bench --out "$GITHUB_WORKSPACE/dig.json" --realtime

# Cargo overhead benchmark (10 crates against an empty bed): three runs,
# checked on the median (FATE-131), a ratio one slow runner can move.
for i in 1 2 3; do
  example fate-game cargo_bench --out "$GITHUB_WORKSPACE/cargo-$i.json"
done

# Ability systems budget (30 players; FATE-51).
example fate-game ability_bench --out "$GITHUB_WORKSPACE/abilities.json"

# Hollow drone budgets (24 drones, nav tile; FATE-50): three runs, median.
for i in 1 2 3; do
  example fate-game hollow_bench --out "$GITHUB_WORKSPACE/hollow-$i.json"
done

# 200 Skitters on the navmesh across the Mission 2 map, on the activity
# server (FATE-126).
cargo run --release -p fate-server-activity --example swarm_bench -- --out "$GITHUB_WORKSPACE/swarm.json"
target/release/fate-tools budget-check swarm.json perf-budgets.toml sim.hollow200_tick_ms=hollow200_driving_ms

# Fleet step cost and bench.fleet30 (FATE-109): five runs of the full 1,800
# ticks (the lanes touch from about tick 840; FATE-131), budget on the
# median p99.
example fate-game fleet_cost --out "$GITHUB_WORKSPACE/fleet.json" \
  --assembly-out "$GITHUB_WORKSPACE/assembly.json"
target/release/fate-sim-run --scenario bench.fleet30 --ticks 1800 --report json > fleet30.json
for i in 2 3 4 5; do
  target/release/fate-sim-run --scenario bench.fleet30 --ticks 1800 --report json > fleet30-$i.json
done
cat fleet30.json fleet30-*.json

# bench.brawl30 (FATE-62): 30 bots fight on the Scrapyard Brawl's yard, wrecks
# and respawns included. Five runs of 1,800 ticks, budget on the median p99.
target/release/fate-sim-run --scenario bench.brawl30 --ticks 1800 --report json > brawl30.json
for i in 2 3 4 5; do
  target/release/fate-sim-run --scenario bench.brawl30 --ticks 1800 --report json > brawl30-$i.json
done
cat brawl30.json brawl30-*.json

# Projectile benchmark (500 rounds in flight; FATE-49).
example fate-game projectile_bench --out "$GITHUB_WORKSPACE/projectiles.json"

# Garage screen budgets (20 vehicles, 500 items; FATE-98).
example fate-client-web garage_open_bench --out "$GITHUB_WORKSPACE/garage.json"
# Water benchmark (mesh time per chunk, water chunks; FATE-137).
example fate-world water_bench --out "$GITHUB_WORKSPACE/water.json"

# Wire protocol benchmark (30-player snapshots; FATE-54), checked by
# budget-check against [net]; a breach fails the step after perf-check runs.
example fate-net net_bench --out "$GITHUB_WORKSPACE/net.json"
net_status=0
target/release/fate-tools budget-check net.json perf-budgets.toml \
  net.encode30_us net.decode30_us net.full30_datagrams net.snapshot30_bytes net.input_frame_bytes \
  || net_status=$?
# Remote vehicle interpolation and wobble, 29 vehicles a frame (FATE-58).
cargo run --release -p fate-net --example interp_bench -- --out "$GITHUB_WORKSPACE/interp.json"
target/release/fate-tools budget-check interp.json perf-budgets.toml net.interp29_ms || net_status=$?
# Thirty real connections: the simulation thread's part of a snapshot (FATE-56).
cargo run --release -p fate-server-activity --example net_load -- --out "$GITHUB_WORKSPACE/net-load.json"
target/release/fate-tools budget-check net-load.json perf-budgets.toml net.server_send30_cpu_us || net_status=$?
# Prediction: a 20-tick re-run after a rewind (FATE-57).
cargo run --release -p fate-game --example resim_bench -- --out "$GITHUB_WORKSPACE/resim.json"
target/release/fate-tools budget-check resim.json perf-budgets.toml net.resim20_ms || net_status=$?

# Loading parts and assembling a vehicle (fleet_cost, above).
target/release/fate-tools budget-check assembly.json perf-budgets.toml \
  sim.load_parts_ms sim.assemble_pickup_ms || net_status=$?
# Lag compensation: the hit-box history's cost per tick (FATE-59).
cargo run --release -p fate-server-activity --example lagcomp_bench -- --out "$GITHUB_WORKSPACE/lagcomp.json"
target/release/fate-tools budget-check lagcomp.json perf-budgets.toml net.lagcomp_history_ms=history_record_ms || net_status=$?

# World generation benchmark.
example fate-world worldgen_bench --out "$GITHUB_WORKSPACE/gen.json"

# The reference snippets are generated, not committed (FATE-134), then the
# docs build is timed.
target/release/fate-tools docs-gen
start=$(date +%s.%N)
mkdocs build --strict -q
docs_s=$(echo "$(date +%s.%N) - $start" | bc)

target/release/fate-tools perf-check report.json report-2.json report-3.json report-4.json report-5.json perf-budgets.toml \
  --wasm dist/web/fate_client_web_bg.wasm \
  --docs-build-s "$docs_s" \
  --mesh-json mesh-native.json \
  --mesh-wasm-json mesh-out/mesh-wasm.json \
  --dig-json dig.json \
  --gen-json gen.json \
  --cargo-json cargo-1.json --cargo-json cargo-2.json --cargo-json cargo-3.json \
  --hollow-json hollow-1.json --hollow-json hollow-2.json --hollow-json hollow-3.json \
  --abilities-json abilities.json \
  --fleet30-json fleet30.json --fleet30-json fleet30-2.json --fleet30-json fleet30-3.json \
  --fleet30-json fleet30-4.json --fleet30-json fleet30-5.json \
  --brawl30-json brawl30.json --brawl30-json brawl30-2.json --brawl30-json brawl30-3.json \
  --brawl30-json brawl30-4.json --brawl30-json brawl30-5.json \
  --projectiles-json projectiles.json \
  --garage-json garage.json \
  --water-json water.json \
  --calib-json calib.json \
  --baseline baseline/perf-result.json \
  --out perf-result.json
exit "$net_status"
