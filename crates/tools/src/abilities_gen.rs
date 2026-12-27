//! Lineage and core chip reference pages (FATE-51): chip point totals and
//! what four chips sum to, the stat effects, and Conduit's abilities with a
//! Storm Host damage chart.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::abilities;
use fate_meta::Rarity;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// P(X >= k) for X ~ Binomial(n, p), by direct summation.
#[allow(dead_code)]
fn binom_tail(n: u32, p: f64, k: u32) -> f64 {
    let mut pmf = (1.0 - p).powi(n as i32);
    let mut tail = 0.0;
    for i in 0..=n {
        if i >= k {
            tail += pmf;
        }
        pmf *= (n - i) as f64 / (i + 1) as f64 * p / (1.0 - p);
    }
    tail
}

/// The smallest k with P(X <= k) >= q.
#[allow(dead_code)]
fn binom_quantile(n: u32, p: f64, q: f64) -> u32 {
    (0..=n)
        .find(|k| 1.0 - binom_tail(n, p, k + 1) >= q)
        .unwrap_or(n)
}

/// The pmf of Binomial(n, p).
fn binom_pmf(n: u32, p: f64) -> Vec<f64> {
    let mut out = vec![0.0; n as usize + 1];
    let mut pmf = (1.0 - p).powi(n as i32);
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = pmf;
        let i = i as u32;
        if i < n {
            pmf *= (n - i) as f64 / (i + 1) as f64 * p / (1.0 - p);
        }
    }
    out
}

fn convolve(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

fn mix(parts: &[(f64, Vec<f64>)]) -> Vec<f64> {
    let len = parts.iter().map(|p| p.1.len()).max().unwrap_or(0);
    let mut out = vec![0.0; len];
    for (w, pmf) in parts {
        for (i, x) in pmf.iter().enumerate() {
            out[i] += w * x;
        }
    }
    out
}

/// One stat's points over four chips of `m` points each, three ways: the
/// old even spread, a random set with the slot weights, and a matched set
/// (two chips with it as primary, two as secondary).
fn chip_models(m: u32) -> [Vec<f64>; 3] {
    let c = abilities::chips();
    let (wp, ws) = (c.weights.primary as f64, c.weights.secondary as f64);
    let other = (1.0 - wp - ws) / 4.0;
    let even = binom_pmf(4 * m, 1.0 / 6.0);
    // In a slot that lists the stat as a primary option it is the primary a
    // third of the time; in a slot that lists it as a secondary option it is
    // the secondary a third of the time; otherwise it is one of the four.
    let as_primary_slot = mix(&[
        (1.0 / 3.0, binom_pmf(m, wp)),
        (2.0 / 3.0, binom_pmf(m, other)),
    ]);
    let as_secondary_slot = mix(&[
        (1.0 / 3.0, binom_pmf(m, ws)),
        (2.0 / 3.0, binom_pmf(m, other)),
    ]);
    let random = convolve(
        &convolve(&as_primary_slot, &as_primary_slot),
        &convolve(&as_secondary_slot, &as_secondary_slot),
    );
    let p = binom_pmf(m, wp);
    let q = binom_pmf(m, ws);
    let matched = convolve(&convolve(&p, &p), &convolve(&q, &q));
    [even, random, matched]
}

fn mean(pmf: &[f64]) -> f64 {
    pmf.iter().enumerate().map(|(i, x)| i as f64 * x).sum()
}

fn at_least(pmf: &[f64], k: usize) -> f64 {
    pmf.iter().skip(k).sum()
}

fn chips_page() -> GeneratedFile {
    let c = abilities::chips();
    let cap = c.stat_cap as usize;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/core_chips.ron -->\n\n");
    t.push_str("| Rarity | Points per chip | Before (even spread): mean, chance of the cap | After, a random set: mean, chance of the cap | After, a matched set: mean, chance of the cap |\n| --- | --- | --- | --- | --- |\n");
    for r in [
        Rarity::Common,
        Rarity::Uncommon,
        Rarity::Rare,
        Rarity::Legendary,
    ] {
        let (lo, hi) = c.total(r);
        let m = (lo as u32 + hi as u32) / 2;
        let [even, random, matched] = chip_models(m);
        let cell = |pmf: &[f64]| format!("{:.1}, {:.1} %", mean(pmf), 100.0 * at_least(pmf, cap));
        let _ = writeln!(
            t,
            "| {r:?} | {lo}–{hi} | {} | {} | {} |",
            cell(&even),
            cell(&random),
            cell(&matched)
        );
    }
    let (lo, hi) = c.total(Rarity::Legendary);
    let [even, random, matched] = chip_models((lo as u32 + hi as u32) / 2);
    let mut points = vec![];
    for (name, pmf) in [
        ("before: even spread", &even),
        ("after: a random set", &random),
        ("after: a matched set", &matched),
    ] {
        for (k, p) in pmf
            .iter()
            .enumerate()
            .filter(|(k, _)| k % 2 == 0 && *k <= 160)
        {
            points.push(format!(
                "{{\"model\": \"{name}\", \"points\": {k}, \"p\": {:.5}}}",
                100.0 * p
            ));
        }
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str("  \"description\": \"One stat summed over four Legendary chips: before the slot weights, and after them for a random set and a matched set (tunable)\",\n");
    t.push_str("  \"width\": \"container\",\n  \"height\": 240,\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str(
        "  \"layer\": [\n    {\"mark\": {\"type\": \"line\", \"tooltip\": true}, \"encoding\": {\n",
    );
    t.push_str("      \"x\": {\"field\": \"points\", \"type\": \"quantitative\", \"title\": \"points in one stat, four Legendary chips\"},\n");
    t.push_str("      \"y\": {\"field\": \"p\", \"type\": \"quantitative\", \"title\": \"% of loadouts\"},\n");
    t.push_str(
        "      \"color\": {\"field\": \"model\", \"type\": \"nominal\", \"title\": null}}},\n",
    );
    let _ = writeln!(
        t,
        "    {{\"data\": {{\"values\": [{{\"x\": {cap}}}]}}, \"mark\": {{\"type\": \"rule\", \"strokeDash\": [6, 4], \"color\": \"#c62828\"}}, \"encoding\": {{\"x\": {{\"field\": \"x\", \"type\": \"quantitative\"}}}}}}\n  ]\n}}\n```"
    );
    t.push_str("\nThe dashed line is the cap. With the slot weights, a matched set of four chips reaches it; a random set, and the old even spread, almost never do.\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/core-chip-totals.md"),
        contents: t,
    }
}

fn effects_page() -> GeneratedFile {
    let c = abilities::chips();
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/core_chips.ron, data/lineages/conduit.ron -->\n\n");
    let l = abilities::lineage("lineage.conduit").expect("conduit");
    let d = l.def();
    t.push_str("| Stat points | Super charge rate | EMP cooldown | Dash cooldown | Damage resistance | Steering rate | Aim-assist cone | Heat and reload |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    let mut points = vec![];
    for p in [0u8, 25, 50, 75, 100] {
        let tot = fate_meta::chips::ChipTotals([p; 6]);
        let _ = writeln!(
            t,
            "| {p} | ×{:.2} | {:.1} s | {:.1} s | {:.1} % | ×{:.3} | {:.1}° | ×{:.2} |",
            c.super_rate(&tot),
            d.emp.cooldown_s * c.cooldown_mult(p),
            d.dash.cooldown_s * c.cooldown_mult(p),
            100.0 * c.resistance(&tot),
            c.steer_mult(&tot),
            c.aim_cone_deg(&tot),
            c.overclock_mult(&tot)
        );
    }
    for p in (0..=100u8).step_by(5) {
        let tot = fate_meta::chips::ChipTotals([p; 6]);
        for (name, v) in [
            ("Super charge rate (Resonance)", c.super_rate(&tot)),
            ("Cooldown (Pulse, Surge)", c.cooldown_mult(p)),
            ("Damage taken (Integrity)", 1.0 - c.resistance(&tot)),
            ("Heat and reload (Overclock)", c.overclock_mult(&tot)),
        ] {
            points.push(format!(
                "{{\"points\": {p}, \"effect\": \"{name}\", \"x\": {v:.4}}}"
            ));
        }
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str(
        "  \"description\": \"Stat effects against summed points (multipliers, tunable)\",\n",
    );
    t.push_str("  \"width\": \"container\",\n  \"height\": 240,\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str("  \"mark\": {\"type\": \"line\", \"tooltip\": true},\n  \"encoding\": {\n");
    t.push_str("    \"x\": {\"field\": \"points\", \"type\": \"quantitative\", \"title\": \"summed stat points\"},\n");
    t.push_str("    \"y\": {\"field\": \"x\", \"type\": \"quantitative\", \"title\": \"multiplier\", \"scale\": {\"zero\": false}},\n");
    t.push_str("    \"color\": {\"field\": \"effect\", \"type\": \"nominal\", \"title\": null}\n  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/core-chip-effects.md"),
        contents: t,
    }
}

fn conduit_page() -> GeneratedFile {
    let l = abilities::lineage("lineage.conduit").expect("conduit");
    let d = l.def();
    let s = &d.storm_host;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/lineages/conduit.ron -->\n\n");
    t.push_str("| Ability | Slot | Numbers | Cell energy |\n| --- | --- | --- | --- |\n");
    let _ = writeln!(
        t,
        "| Storm Host | Super | {} s; every {} s, up to {} enemies within {} m take {}; each hit chains once within {} m for {:.0} %. Meter {} | {} kWh |",
        s.duration_s,
        s.interval_s,
        s.max_targets,
        s.radius_m,
        s.damage,
        s.chain_radius_m,
        100.0 * s.chain_frac,
        s.meter_max,
        s.energy_kwh
    );
    let _ = writeln!(
        t,
        "| EMP burst | Pulse | thrown {} m, radius {} m; engines stall {} s ({} ticks), drones disabled {} s; cooldown {} s | {} kWh |",
        d.emp.throw_m,
        d.emp.radius_m,
        d.emp.engine_stall_s,
        abilities::ticks(d.emp.engine_stall_s),
        d.emp.drone_disable_s,
        d.emp.cooldown_s,
        d.emp.energy_kwh
    );
    let _ = writeln!(
        t,
        "| Magnetic dash | Surge | Δv {} m/s sideways at the centre of mass; {} charges, {} s each | {} kWh |",
        d.dash.delta_v_mps, d.dash.charges, d.dash.cooldown_s, d.dash.energy_kwh
    );
    let mut points = vec![];
    let strikes = (s.duration_s / s.interval_s).floor() as u32;
    for n in 1..=12u32 {
        // n enemies close together: min(n, 4) strikes, and chains to as many
        // of the rest as there are strikes.
        let primary = n.min(s.max_targets as u32);
        let chains = (n - primary).min(primary);
        let per = primary as f32 * s.damage + chains as f32 * s.damage * s.chain_frac;
        points.push(format!(
            "{{\"enemies\": {n}, \"what\": \"per strike\", \"damage\": {per}}}"
        ));
        points.push(format!(
            "{{\"enemies\": {n}, \"what\": \"whole Super ({strikes} strikes)\", \"damage\": {}}}",
            per * strikes as f32
        ));
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str("  \"description\": \"Storm Host damage against the number of grouped enemies (no enemy dies; tunable)\",\n");
    t.push_str("  \"width\": \"container\",\n  \"height\": 220,\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str("  \"mark\": {\"type\": \"line\", \"point\": true, \"tooltip\": true},\n  \"encoding\": {\n");
    t.push_str("    \"x\": {\"field\": \"enemies\", \"type\": \"quantitative\", \"title\": \"enemies grouped within the chain radius\"},\n");
    t.push_str("    \"y\": {\"field\": \"damage\", \"type\": \"quantitative\", \"title\": \"total damage\"},\n");
    t.push_str("    \"color\": {\"field\": \"what\", \"type\": \"nominal\", \"title\": null}\n  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/lineage-conduit.md"),
        contents: t,
    }
}

/// Every lineage and core chip page.
pub fn generate(_root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    Ok(vec![chips_page(), effects_page(), conduit_page()])
}
