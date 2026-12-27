//! Lineage and core chip reference pages (FATE-51): chip point totals and
//! what four chips sum to, the stat effects, and Conduit's abilities with a
//! Storm Host damage chart.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::abilities;
use fate_meta::Rarity;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// P(X >= k) for X ~ Binomial(n, p), by direct summation.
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
fn binom_quantile(n: u32, p: f64, q: f64) -> u32 {
    (0..=n)
        .find(|k| 1.0 - binom_tail(n, p, k + 1) >= q)
        .unwrap_or(n)
}

fn chips_page() -> GeneratedFile {
    let c = abilities::chips();
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/core_chips.ron -->\n\n");
    t.push_str("| Rarity | Points per chip | Mean per stat (one chip) | Four chips: mean per stat | Four chips: 95th percentile | Chance a stat reaches the cap (100) |\n| --- | --- | --- | --- | --- | --- |\n");
    let mut points = vec![];
    for r in [
        Rarity::Common,
        Rarity::Uncommon,
        Rarity::Rare,
        Rarity::Legendary,
    ] {
        let (lo, hi) = c.total(r);
        let mid = (lo as u32 + hi as u32) / 2;
        // Each point lands on one of six stats, so a stat over four chips of
        // about `mid` points is Binomial(4 mid, 1/6).
        let n = 4 * mid;
        let p = 1.0 / 6.0;
        let mean = n as f64 * p;
        let q95 = binom_quantile(n, p, 0.95);
        let cap = binom_tail(n, p, c.stat_cap as u32);
        let _ = writeln!(
            t,
            "| {r:?} | {lo}–{hi} | {:.1} | {mean:.1} | {q95} | {:.1e} |",
            mid as f64 / 6.0,
            cap
        );
        for k in (0..=n.min(140)).step_by(2) {
            let pk = binom_tail(n, p, k) - binom_tail(n, p, k + 1);
            points.push(format!(
                "{{\"rarity\": \"{r:?}\", \"points\": {k}, \"p\": {:.5}}}",
                100.0 * pk
            ));
        }
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str("  \"description\": \"Distribution of one stat summed over four chips of the same rarity (tunable)\",\n");
    t.push_str("  \"width\": \"container\",\n  \"height\": 240,\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str(
        "  \"layer\": [\n    {\"mark\": {\"type\": \"line\", \"tooltip\": true}, \"encoding\": {\n",
    );
    t.push_str("      \"x\": {\"field\": \"points\", \"type\": \"quantitative\", \"title\": \"points in one stat, four chips\"},\n");
    t.push_str("      \"y\": {\"field\": \"p\", \"type\": \"quantitative\", \"title\": \"% of loadouts\"},\n");
    t.push_str("      \"color\": {\"field\": \"rarity\", \"type\": \"nominal\", \"sort\": [\"Common\", \"Uncommon\", \"Rare\", \"Legendary\"], \"scale\": {\"range\": [\"#9e9e9e\", \"#43a047\", \"#1e88e5\", \"#8e24aa\"]}}}},\n");
    let _ = writeln!(
        t,
        "    {{\"data\": {{\"values\": [{{\"x\": {}}}]}}, \"mark\": {{\"type\": \"rule\", \"strokeDash\": [6, 4], \"color\": \"#c62828\"}}, \"encoding\": {{\"x\": {{\"field\": \"x\", \"type\": \"quantitative\"}}}}}}\n  ]\n}}\n```",
        c.stat_cap
    );
    t.push_str("\nThe dashed line is the cap. A stat only reaches it when the player stacks chips that favour it.\n");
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
