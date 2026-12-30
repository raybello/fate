# Phase 3 cost: CPU, bandwidth and price per 1,000 players

FATE-67 asks for CPU and bandwidth per instance, and the cost per 1,000 concurrent players (CCU),
reported. This page puts the load test ([Phase 3 load](phase-3-load.md)) and the mixed match's
network measurement together, on a named x86_64 cloud machine, with the price source and its date.

!!! summary "1,000 concurrent players, on AWS c6a.2xlarge in us-east-1 (prices read 30 December 2026)"
    - **Compute:** 34 instances of 30 players on **5 machines**, at **$1.53 an hour**.
    - **Bandwidth out:** **$2.12 an hour** as measured (6.55 KB/s a player). The protocol's synthetic worst case (every vehicle changing every snapshot) would cost **$10.95 an hour**.
    - **Total:** **$3.65 an hour** as measured, **$12.48** in the worst case. That is **0.37 to 1.25 cents per player-hour**, on demand, before any discount.

## Per instance

One activity server instance holds 30 players at 60 Hz.

| Measure (30 players) | Value | Source |
| --- | --- | --- |
| CPU, share of one x86_64 vCPU | **36.9 %** | the nightly load test on GitHub's hosted Linux, `server.yard30`, 30 bots, 5 % loss, 5 minutes ([run 52694446689](https://github.com/raybello/fate/actions/runs/52694446689)) |
| Tick p99 / slowest tick (same run) | 8.3 ms / 12.65 ms | the same run |
| CPU, share of one Apple M1 core | 29 to 33 % | [Phase 3 load](phase-3-load.md), lowest of five runs and one paced run |
| Peak memory | 58 to 65 MB | [Phase 3 load](phase-3-load.md); the 10-minute activity soak (#258): 65 MB |
| Bytes out, measured | **196.5 KB/s** (6.55 KB/s a player) | the mixed match (#259): 15 desktop and 15 browser players for 60 s, from the server's `fate_bytes_out_total` |
| Bytes out, synthetic worst case | 1.01 MB/s (33.8 KB/s a player) | `net_bench`: a steady 30-vehicle snapshot is 1,087 bytes, 30 times a second (32.6 KB/s), plus the own-vehicle state, about 77 bytes 15 times a second (1.2 KB/s) |
| Bytes in | about 1.3 KB/s a player | inputs: 8 frames of about 7 bytes, 60 times a second; inbound transfer is free on AWS |

GitHub's hosted Linux runners are mostly AMD EPYC 7763 (Zen 3, the reference runner in
`perf-budgets.toml`). That run didn't log its CPU; `scripts/ci/server-load.sh` now does
(`fate-67-load-budgets`). AWS's **c6a** family runs AMD EPYC 7R13, the same Zen 3 generation, so the
runner's per-vCPU numbers carry over.

## Instances per machine

Phase 3 load keeps the plan's rule of **one vCPU per instance and one spare**. A crash can take a
tick to 12.65 ms, three quarters of a vCPU, so an instance needs its own vCPU to keep its worst
ticks. Memory is not the limit: 7 instances need under 0.5 GB of the machine's 16 GB.

$$\text{instances} = \left\lceil \frac{P}{30} \right\rceil, \qquad
\text{machines} = \left\lceil \frac{\text{instances}}{v - 1} \right\rceil$$

On a **c6a.2xlarge** ($v = 8$ vCPUs, 16 GB), that is 7 instances, so 210 players a machine.

Worked example, $P = 1{,}000$: $\lceil 1{,}000 / 30 \rceil = 34$ instances, and
$\lceil 34 / 7 \rceil = 5$ machines.

## Price

| Item | Price | Source, read 30 December 2026 |
| --- | --- | --- |
| c6a.2xlarge, Linux, on demand, us-east-1 | $0.306 an hour | [DoiT](https://www.doit.com/compute/compute/aws/us-east-1/c6a.2xlarge), [cloudprice.net](https://cloudprice.net/aws/ec2/instances/c6a.2xlarge) and [Holori](https://calculator.holori.com/aws/ec2/c6a.2xlarge) agree; check against the [EC2 on-demand page](https://aws.amazon.com/ec2/pricing/on-demand/) |
| Data out to the internet, first 10 TB a month | $0.09 a GB | [Amazon VPC pricing](https://aws.amazon.com/vpc/pricing/) example and [DigitalOcean's AWS egress guide](https://www.digitalocean.com/resources/articles/aws-egress-costs) |

$$\text{cost per hour} = \text{machines} \times 0.306 + \frac{P \times b \times 3{,}600}{10^9} \times 0.09$$

with $b$ the bytes out a player each second.

| 1,000 CCU, per hour | Measured ($b$ = 6,550) | Worst case ($b$ = 33,800) |
| --- | --- | --- |
| Compute: 5 × c6a.2xlarge | $1.53 | $1.53 |
| Bandwidth out: 23.6 GB / 121.7 GB | $2.12 | $10.95 |
| **Total** | **$3.65** | **$12.48** |
| Per player-hour | 0.37 ¢ | 1.25 ¢ |

Worked example, measured: $5 \times 0.306 = 1.53$, and $1{,}000 \times 6{,}550 \times 3{,}600 / 10^9 = 23.6$ GB at
$0.09 is $2.12, so $3.65 an hour.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Cost of 1,000 concurrent players per hour, compute and bandwidth, measured and worst case",
  "width": "container",
  "height": 220,
  "data": {"values": [
    {"case": "Measured", "part": "Compute", "usd": 1.53},
    {"case": "Measured", "part": "Bandwidth out", "usd": 2.12},
    {"case": "Worst case", "part": "Compute", "usd": 1.53},
    {"case": "Worst case", "part": "Bandwidth out", "usd": 10.95}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "y": {"field": "case", "type": "nominal", "title": null},
    "x": {"field": "usd", "type": "quantitative", "stack": "zero", "title": "US dollars an hour, 1,000 players"},
    "color": {"field": "part", "type": "nominal", "title": null}
  }
}
```

**Bandwidth, not CPU, sets the price.** The measured players drove with little contact. A match
full of crashes changes more records each snapshot and moves towards the worst case. The levers are
the snapshot's interest radius and detail tiers (FATE-54), a cheaper egress provider, or a
committed-use discount on egress. Compute is under a third of the measured bill.

!!! info "Differences from Plane"
    - The **reference server** (an x86_64 cloud machine with its ADR) is not chosen yet. This page
      prices the c6a class because GitHub's runner, where the nightly numbers come from, is the
      same CPU generation. A ten-minute run of each activity on a real c6a would confirm it.
    - Prices are **on demand, one region, before discounts**. Savings plans or spot capacity cut
      compute by roughly a third to a half; egress needs a separate deal.
    - An **empty or waiting server** costs as much CPU as a full one (see Phase 3 load). The
      orchestrator starts servers only for players on their way, so this page counts full
      instances only.
