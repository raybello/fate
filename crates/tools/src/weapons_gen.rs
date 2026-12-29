//! Reference tables for the light weapons (FATE-49): the machine gun
//! archetypes, mounts, shared stats and armour from `data/weapons/mg.ron`,
//! the perks from `data/perks/weapons.ron`, the weapon parts from
//! `data/parts/`, and a chart of damage against distance.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::weapons::{
    ModOp, Mount, PerkHook, ProjectileModel, WeaponProfile, WeaponsConfig, resolve,
};
use fate_sim::vehicle::PartLibrary;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn read(root: &Path, rel: &str) -> Result<String, DocsGenError> {
    let path = root.join(rel);
    std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io { path, source })
}

/// Rounds fired in one burst before the gun overheats.
fn rounds_to_overheat(cfg: &WeaponsConfig) -> u32 {
    let s = &cfg.weapons.shared;
    (s.heat_capacity / s.heat_per_shot).floor() as u32 + 1
}

/// Sustained damage per second over many magazines and heat locks: a burst
/// to the heat lock or the magazine's end, whichever comes first, then the
/// lock or the reload (the longer if both), repeated.
fn sustained_dps(cfg: &WeaponsConfig, p: &WeaponProfile) -> f32 {
    let s = &cfg.weapons.shared;
    // From cold: rounds until the lock; after a lock the gun has cooled by
    // the lock's worth of dissipation and fires again.
    let after_lock = ((s.heat_dissipation_per_s * s.overheat_lock_s) / s.heat_per_shot).floor();
    let burst = after_lock.min(p.magazine as f32).max(1.0);
    let pause = if burst >= p.magazine as f32 {
        p.reload_s
    } else {
        s.overheat_lock_s
    };
    let t = burst * p.interval_s() + pause;
    burst * p.damage / t
}

fn hook_text(h: &PerkHook) -> String {
    match h {
        PerkHook::SpeedAbove { kmh, damage_mul } => {
            format!("×{damage_mul} damage above {kmh} km/h")
        }
        PerkHook::KillRefill { magazine_frac } => {
            format!(
                "a kill refills {:.0}% of the magazine",
                magazine_frac * 100.0
            )
        }
        PerkHook::NearAlly {
            radius_m,
            resistance,
        } => format!(
            "{:.0}% damage resistance within {radius_m} m of an ally",
            resistance * 100.0
        ),
    }
}

fn model_text(m: ProjectileModel) -> String {
    match m {
        ProjectileModel::Hitscan => "Hitscan".into(),
        ProjectileModel::Ray { speed } => format!("Ray ({speed:.0} m/s)"),
        ProjectileModel::Ballistic {
            speed,
            gravity_scale,
            drag,
            thrust,
            burn_s,
        } => {
            if thrust > 0.0 && burn_s > 0.0 {
                format!(
                    "Ballistic ({speed:.0} m/s, {gravity_scale:.1} g, thrust {thrust:.0} m/s² for {burn_s:.1} s)"
                )
            } else if drag > 0.0 {
                format!("Ballistic ({speed:.0} m/s, {gravity_scale:.1} g, drag {drag:.3})")
            } else {
                format!("Ballistic ({speed:.0} m/s, {gravity_scale:.1} g)")
            }
        }
    }
}

fn render_archetypes(cfg: &WeaponsConfig, lib: &PartLibrary) -> GeneratedFile {
    let w = &cfg.weapons;
    let s = &w.shared;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/weapons/mg.ron, data/parts/weapon_*.ron -->\n\n");
    t.push_str("| Archetype | Name | rpm | Damage | Burst DPS | Interval (ms) | Magazine empties in (s) | Rounds to overheat | Sustained DPS | Reticle | Projectile |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for (id, a) in &w.archetypes {
        let Ok(p) = resolve(cfg, id, &[]) else {
            continue;
        };
        let _ = writeln!(
            t,
            "| `{id}` | {} | {:.0} | {:.0} | {:.0} | {:.1} | {:.1} | {} | {:.0} | `{}` | {} |",
            a.name,
            p.rpm,
            p.damage,
            p.rpm / 60.0 * p.damage,
            p.interval_s() * 1000.0,
            p.magazine as f32 * p.interval_s(),
            rounds_to_overheat(cfg),
            sustained_dps(cfg, &p),
            p.reticle,
            model_text(p.projectile),
        );
    }
    t.push_str("\n| Shared stat | Value |\n| --- | --- |\n");
    let rows = [
        ("Muzzle speed", format!("{} m/s", s.muzzle_mps)),
        ("Gravity on the round", format!("{} g", s.gravity_g)),
        ("Magazine", format!("{} rounds", s.magazine)),
        ("Reload", format!("{} s", s.reload_s)),
        ("Heat per shot", format!("{}", s.heat_per_shot)),
        ("Heat capacity", format!("{}", s.heat_capacity)),
        (
            "Cooling (when locked, or after the delay)",
            format!("{} per s", s.heat_dissipation_per_s),
        ),
        (
            "Cooling delay (after the last round)",
            format!("{} s", s.cool_delay_s),
        ),
        (
            "Overheat lock (cools during it)",
            format!("{} s", s.overheat_lock_s),
        ),
        (
            "Falloff",
            format!(
                "{} m to {} m, down to {:.0}%",
                s.falloff_start_m,
                s.falloff_end_m,
                s.falloff_min * 100.0
            ),
        ),
        ("Range", format!("{} m", s.max_range_m)),
        ("Tracers", format!("one in {}", s.tracer_every)),
        (
            "Spread",
            format!(
                "{}° at stability 0 to {}° at 100 (base {})",
                s.spread_max_deg, s.spread_min_deg, s.stability
            ),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    t.push_str("\n| Mount | Turret yaw (°/s) | Pitch (°) |\n| --- | --- | --- |\n");
    for (size, m) in &w.mounts {
        let _ = writeln!(
            t,
            "| {size:?} | {} | {} to +{} |",
            m.yaw_deg_s, m.pitch_min_deg, m.pitch_max_deg
        );
    }
    t.push_str("\n| Armour | Damage stopped |\n| --- | --- |\n");
    for (k, m) in &w.armour {
        let _ = writeln!(t, "| {k:?} | {:.0}% |", m * 100.0);
    }
    t.push_str("\n| Weapon part | Archetype | Perks | Mass (kg) | Health | Model |\n| --- | --- | --- | --- | --- | --- |\n");
    for (id, p) in &lib.parts {
        let Some(wp) = p.weapon() else { continue };
        let _ = writeln!(
            t,
            "| `{id}` | `{}` | {} | {:.0} | {:.0} | `{}` |",
            wp.archetype,
            if wp.perks.is_empty() {
                "none".to_string()
            } else {
                wp.perks.join(", ")
            },
            p.mass,
            p.health,
            p.mesh.split('#').next().unwrap_or_default()
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/weapons-archetypes.md"),
        contents: t,
    }
}

fn render_perks(cfg: &WeaponsConfig) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/perks/weapons.ron, data/weapons/mg.ron -->\n\n");
    t.push_str("| Column | Perk | Name | Weight | Always | When |\n| --- | --- | --- | --- | --- | --- |\n");
    for c in &cfg.perks.columns {
        for p in &c.perks {
            let mods: Vec<String> = p
                .mods
                .iter()
                .map(|m| match m.op {
                    ModOp::Add => format!("{} {:+}", m.stat, m.value),
                    ModOp::Mul => format!("{} ×{}", m.stat, m.value),
                })
                .collect();
            let _ = writeln!(
                t,
                "| `{}` | `{}` | {} | {} | {} | {} |",
                c.name,
                p.id,
                p.name,
                p.weight,
                mods.join(", "),
                cfg.weapons
                    .perk_hooks
                    .get(&p.id)
                    .map(hook_text)
                    .unwrap_or_default()
            );
        }
    }
    let _ = writeln!(
        t,
        "\nEvery Common carries the stock perk `{}` ({}), which does nothing.",
        cfg.perks.stock.id, cfg.perks.stock.name
    );
    t.push_str("\nEach archetype with each always-on perk (rpm / damage / stability / range):\n\n");
    let mut names: Vec<&String> = Vec::new();
    for c in &cfg.perks.columns {
        for p in c.perks.iter().filter(|p| !p.mods.is_empty()) {
            if !names.contains(&&p.id) {
                names.push(&p.id);
            }
        }
    }
    let _ = write!(t, "| Archetype | No perk |");
    for n in &names {
        let _ = write!(t, " `{n}` |");
    }
    t.push_str("\n| --- | --- |");
    for _ in &names {
        t.push_str(" --- |");
    }
    t.push('\n');
    let cell = |p: &WeaponProfile| {
        format!(
            "{:.0} / {} / {:.0} / {:.0}",
            p.rpm,
            (p.damage * 10.0).round() / 10.0,
            p.stability,
            p.range
        )
    };
    for id in cfg.weapons.archetypes.keys() {
        let Ok(base) = resolve(cfg, id, &[]) else {
            continue;
        };
        let _ = write!(t, "| `{id}` | {} |", cell(&base));
        for n in &names {
            if let Ok(p) = resolve(cfg, id, &[(*n).clone()]) {
                let _ = write!(t, " {} |", cell(&p));
            }
        }
        t.push('\n');
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/weapons-perks.md"),
        contents: t,
    }
}

/// Damage per round against distance, per archetype, bare and through
/// each armour.
fn render_chart(cfg: &WeaponsConfig) -> GeneratedFile {
    let s = &cfg.weapons.shared;
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/weapons/mg.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Damage per round against distance for each machine gun archetype, bare and through sheet steel (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 280,\n");
    let mut pts = Vec::new();
    for id in cfg.weapons.archetypes.keys() {
        let Ok(p) = resolve(cfg, id, &[]) else {
            continue;
        };
        for (armour, label) in [
            (None, "bare"),
            (
                Some(fate_sim::vehicle::ArmourKind::SheetSteel),
                "sheet steel",
            ),
        ] {
            let k = 1.0 - cfg.mitigation(armour);
            for i in 0..=30 {
                let d = i as f32 * s.max_range_m / 30.0;
                pts.push(format!(
                    "{{\"m\": {d:.0}, \"damage\": {:.2}, \"gun\": \"{} ({label})\"}}",
                    p.damage * p.falloff(s, d) * k,
                    id
                ));
            }
        }
    }
    let _ = writeln!(c, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    c.push_str("  \"mark\": {\"type\": \"line\"},\n");
    c.push_str("  \"encoding\": {\"x\": {\"field\": \"m\", \"type\": \"quantitative\", \"title\": \"Distance (m)\"},\n");
    c.push_str("               \"y\": {\"field\": \"damage\", \"type\": \"quantitative\", \"title\": \"Damage per round\"},\n");
    c.push_str("               \"color\": {\"field\": \"gun\", \"type\": \"nominal\", \"title\": \"Archetype\"}}\n");
    c.push_str("}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/weapons-falloff-chart.md"),
        contents: c,
    }
}

/// Heat over time for a Balanced gun: the trigger held (bursts and locks)
/// and feathered (0.5 s on, 0.5 s off), stepped at 60 Hz with the sim's
/// `Mount::step`.
pub fn heat_series(cfg: &WeaponsConfig, feather: bool, seconds: f32) -> Vec<(f32, f32, u32)> {
    let Ok(profile) = resolve(cfg, "mg.balanced", &[]) else {
        return Vec::new();
    };
    let s = &cfg.weapons.shared;
    let mut m = Mount {
        anchor: String::new(),
        label: String::new(),
        size: fate_sim::vehicle::MountSize::Light,
        part: 0,
        rounds: profile.magazine,
        profile,
        yaw: 0.0,
        pitch: 0.0,
        pivot: Default::default(),
        muzzle: Default::default(),
        reload_left: 0.0,
        heat: 0.0,
        lock_left: 0.0,
        cooldown: 0.0,
        fired: 0,
        idle_s: 0.0,
        aligned: true,
        blocked: false,
        shortfall_m: 0.0,
        barrel_dir: Default::default(),
        muzzle_world: Default::default(),
    };
    let dt = 1.0 / 60.0;
    let ticks = (seconds / dt) as u32;
    let mut out = Vec::new();
    for t in 0..ticks {
        let time = t as f32 * dt;
        let firing = !feather || time % 1.0 < 0.5;
        m.step(s, firing, dt);
        if t % 6 == 0 {
            out.push((time, m.heat, m.fired));
        }
    }
    out
}

fn render_heat_chart(cfg: &WeaponsConfig) -> GeneratedFile {
    let s = &cfg.weapons.shared;
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/weapons/mg.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Heat of a Balanced machine gun with the trigger held (bursts, locks, a reload) and feathered 0.5 s on, 0.5 s off (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 280,\n  \"layer\": [\n");
    let mut pts = Vec::new();
    for (feather, label) in [
        (false, "trigger held"),
        (true, "feathered 0.5 s on, 0.5 s off"),
    ] {
        for (t, h, _) in heat_series(cfg, feather, 30.0) {
            pts.push(format!(
                "{{\"s\": {t:.2}, \"heat\": {h:.1}, \"use\": \"{label}\"}}"
            ));
        }
    }
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{}]}}, \"mark\": {{\"type\": \"line\"}},",
        pts.join(", ")
    );
    c.push_str("     \"encoding\": {\"x\": {\"field\": \"s\", \"type\": \"quantitative\", \"title\": \"Time (s)\"},\n");
    c.push_str("                  \"y\": {\"field\": \"heat\", \"type\": \"quantitative\", \"title\": \"Heat\"},\n");
    c.push_str("                  \"color\": {\"field\": \"use\", \"type\": \"nominal\", \"title\": \"Trigger\"}}},\n");
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{{\"heat\": {}}}]}}, \"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 3]}}, \"encoding\": {{\"y\": {{\"field\": \"heat\", \"type\": \"quantitative\"}}}}}}",
        s.heat_capacity
    );
    c.push_str("  ]\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/weapons-heat-chart.md"),
        contents: c,
    }
}

/// The weapons reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let mg = "data/weapons/mg.ron";
    let cfg = WeaponsConfig::parse(&read(root, mg)?, &read(root, "data/perks/weapons.ron")?)
        .map_err(|message| DocsGenError::Data {
            path: root.join(mg),
            message,
        })?;
    let lib = PartLibrary::load_dir(root).map_err(|e| DocsGenError::Data {
        path: root.join("data/parts"),
        message: e.to_string(),
    })?;
    Ok(vec![
        render_archetypes(&cfg, &lib),
        render_perks(&cfg),
        render_chart(&cfg),
        render_heat_chart(&cfg),
        render_reticles(root, &cfg)?,
    ])
}

#[derive(serde::Deserialize)]
struct ReticlesDocFile {
    reticles: std::collections::BTreeMap<String, ReticleDocEntry>,
}

#[derive(serde::Deserialize)]
struct ReticleDocEntry {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    color_accent: Option<String>,
    #[serde(default)]
    spin_deg_s: f32,
}

fn render_reticles(root: &Path, cfg: &WeaponsConfig) -> Result<GeneratedFile, DocsGenError> {
    let rel = "data/reticles.ron";
    let src = read(root, rel)?;
    let rf: ReticlesDocFile = ron::from_str(&src).map_err(|e| DocsGenError::Data {
        path: root.join(rel),
        message: e.to_string(),
    })?;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/reticles.ron, data/weapons/mg.ron -->\n\n");
    t.push_str("| Reticle id | Name | Base | Notes | Weapons |\n");
    t.push_str("| --- | --- | --- | --- | --- |\n");
    for (id, r) in &rf.reticles {
        let weapons: Vec<String> = cfg
            .weapons
            .archetypes
            .iter()
            .filter(|(_, a)| a.reticle == *id)
            .map(|(wid, _)| format!("`{wid}`"))
            .collect();
        let weapons_col = if weapons.is_empty() {
            "—".to_string()
        } else {
            weapons.join(", ")
        };
        let base_col = r
            .base
            .as_deref()
            .map_or("—".to_string(), |b| format!("`{b}`"));
        let mut notes = r.description.clone();
        if let Some(c) = &r.color_accent {
            let _ = write!(notes, " Accent `{c}`.");
        }
        if r.spin_deg_s > 0.0 {
            let _ = write!(notes, " Spin {:.0}°/s.", r.spin_deg_s);
        }
        let _ = writeln!(
            t,
            "| `{id}` | {} | {} | {} | {} |",
            r.name, base_col, notes, weapons_col
        );
    }
    Ok(GeneratedFile {
        path: format!("{GENERATED_DIR}/reticles.md"),
        contents: t,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mg_overheats_on_round_84() {
        assert_eq!(rounds_to_overheat(WeaponsConfig::builtin()), 84);
    }

    #[test]
    fn a_held_trigger_locks_and_feathering_does_not() {
        let cfg = WeaponsConfig::builtin();
        let cap = cfg.weapons.shared.heat_capacity;
        let held = heat_series(cfg, false, 30.0);
        let feathered = heat_series(cfg, true, 30.0);
        assert!(held.iter().any(|p| p.1 > cap));
        assert!(feathered.iter().all(|p| p.1 <= cap), "feathering overheats");
    }

    #[test]
    fn sustained_fire_is_below_burst() {
        let cfg = WeaponsConfig::builtin();
        let p = resolve(cfg, "mg.heavy", &[]).expect("heavy");
        let burst = p.rpm / 60.0 * p.damage;
        let sus = sustained_dps(cfg, &p);
        assert!(sus < burst && sus > 0.5 * burst, "{sus} vs {burst}");
    }
}
