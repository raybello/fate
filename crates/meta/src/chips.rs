//! Core chips (FATE-51, spec 07a §12): `data/core_chips.ron`, the stat sums
//! of an account's four chips, and the effects of those stats. The store
//! rolls chips and keeps them in the account's slots; the game's ability
//! systems read the effects. Both use these functions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::*;

/// One chip archetype.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChipDef {
    /// The archetype key (`"chip.cortex"`).
    pub id: String,
    /// The slot it goes in.
    pub slot: ChipSlot,
    /// Shown name.
    pub name: String,
    /// The stats a chip of this slot can roll as its primary.
    pub primaries: Vec<ChipStat>,
    /// The stats it can roll as its secondary.
    pub secondaries: Vec<ChipStat>,
}

/// How a chip's points split between its primary, its secondary and the
/// other four stats.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChipWeights {
    /// The chance a point goes to the primary.
    pub primary: f32,
    /// The chance it goes to the secondary.
    pub secondary: f32,
}

/// `data/core_chips.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoreChipFile {
    /// File version (1).
    pub version: u32,
    /// One archetype per slot.
    pub chips: Vec<ChipDef>,
    /// The primary and secondary split.
    pub weights: ChipWeights,
    /// Total points a chip rolls, `[min, max]`, by rarity.
    pub totals: Vec<(Rarity, (u8, u8))>,
    /// The cap on a stat summed over the four chips.
    pub stat_cap: u8,
    /// Super charge rate gain per Resonance point.
    pub resonance_per_point: f32,
    /// The cooldown cut at the stat cap.
    pub cooldown_cut_at_cap: f32,
    /// Damage resistance per Integrity point.
    pub integrity_per_point: f32,
    /// The most damage resistance.
    pub integrity_max: f32,
    /// Steering rate gain per Sync point.
    pub sync_steer_per_point: f32,
    /// Aim-assist cone per Sync point, degrees.
    pub sync_aim_deg_per_point: f32,
    /// Heat dissipation and reload gain per Overclock point.
    pub overclock_per_point: f32,
}

impl CoreChipFile {
    /// Parses and checks the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err(format!("core_chips.ron: version {}", f.version));
        }
        for s in ChipSlot::ALL {
            if f.chips.iter().filter(|c| c.slot == s).count() != 1 {
                return Err(format!("core_chips.ron: one chip per slot ({s:?})"));
            }
        }
        for c in &f.chips {
            if c.primaries.is_empty()
                || c.secondaries.is_empty()
                || c.primaries.iter().any(|p| c.secondaries.contains(p))
            {
                return Err(format!(
                    "core_chips.ron: {} needs distinct primaries and secondaries",
                    c.id
                ));
            }
        }
        let w = f.weights;
        if w.primary < 0.0 || w.secondary < 0.0 || w.primary + w.secondary > 1.0 {
            return Err("core_chips.ron: weights must be at least 0 and sum to at most 1".into());
        }
        for r in Rarity::ALL {
            match f.totals.iter().find(|t| t.0 == r) {
                Some((_, (lo, hi))) if lo <= hi => {}
                _ => return Err(format!("core_chips.ron: totals for {r:?}")),
            }
        }
        Ok(f)
    }

    /// The point range for a rarity.
    pub fn total(&self, r: Rarity) -> (u8, u8) {
        self.totals
            .iter()
            .find(|t| t.0 == r)
            .map_or((0, 0), |t| t.1)
    }

    /// The summed stats of the chips in the slots, each capped at
    /// `stat_cap` (07a: "points add up across all four chips, capped at
    /// 100").
    pub fn sum<'a>(&self, chips: impl IntoIterator<Item = &'a [(ChipStat, u8)]>) -> ChipTotals {
        let mut t: BTreeMap<ChipStat, u32> = BTreeMap::new();
        for c in chips {
            for &(s, p) in c {
                *t.entry(s).or_default() += p as u32;
            }
        }
        ChipTotals(
            ChipStat::ALL.map(|s| t.get(&s).copied().unwrap_or(0).min(self.stat_cap as u32) as u8),
        )
    }

    /// Super charge rate multiplier: `1 + Resonance / 100`.
    pub fn super_rate(&self, t: &ChipTotals) -> f32 {
        1.0 + self.resonance_per_point * t.get(ChipStat::Resonance) as f32
    }

    /// Cooldown multiplier from Pulse or Surge: `1 - 0.5 x stat / 100`.
    pub fn cooldown_mult(&self, stat_points: u8) -> f32 {
        1.0 - self.cooldown_cut_at_cap * stat_points.min(self.stat_cap) as f32
            / self.stat_cap as f32
    }

    /// Damage resistance from Integrity: `0.25 % x I`, at most 25 %.
    pub fn resistance(&self, t: &ChipTotals) -> f32 {
        (self.integrity_per_point * t.get(ChipStat::Integrity) as f32).min(self.integrity_max)
    }

    /// Steering rate multiplier from Sync.
    pub fn steer_mult(&self, t: &ChipTotals) -> f32 {
        1.0 + self.sync_steer_per_point * t.get(ChipStat::Sync) as f32
    }

    /// Aim-assist cone from Sync, degrees.
    pub fn aim_cone_deg(&self, t: &ChipTotals) -> f32 {
        self.sync_aim_deg_per_point * t.get(ChipStat::Sync) as f32
    }

    /// Heat dissipation and reload multiplier from Overclock.
    pub fn overclock_mult(&self, t: &ChipTotals) -> f32 {
        1.0 + self.overclock_per_point * t.get(ChipStat::Overclock) as f32
    }
}

/// The capped stat sums of the four chips, in `ChipStat::ALL` order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChipTotals(pub [u8; 6]);

impl ChipTotals {
    /// One stat's sum.
    pub fn get(&self, s: ChipStat) -> u8 {
        self.0[ChipStat::ALL.iter().position(|x| *x == s).unwrap_or(0)]
    }
}
