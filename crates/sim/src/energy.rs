//! The power cell's rules (FATE-97, spec 07a §8; owner-approved, FATE-88):
//! one resource every vehicle runs on, engines included ("alien
//! conversion"). A flat cell slows the vehicle to a crawl but never strands
//! it.
//!
//! - **Drain**, every tick: `drain_kW = engine_kW + ability_kW + idle_kW`.
//!   The engine's output is the wheel power divided by the drivetrain's
//!   efficiency, so this is the spec's `wheel_kW / eff + abilities + 0.2`.
//! - **Limp**: below `limp_below` of capacity the engine's power is capped
//!   at `limp_power_frac` of its rated power and abilities are off; at 0
//!   the cap is `empty_power_frac` (3%), which still climbs the steepest road,
//!   with the drive cut above `empty_top_kmh` (22 km/h) on the flat.
//!
//! The numbers come from `data/power.ron` through fate-game; [`Default`]
//! is the spec's values, for tests.

/// The power cell's rules.
#[derive(Copy, Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerRules {
    /// Below this share of capacity the vehicle limps.
    pub limp_below: f32,
    /// The power cap while limping, as a share of the engine's rated power.
    pub limp_power_frac: f32,
    /// The power floor when the cell is empty, as a share of rated power.
    pub empty_power_frac: f32,
    /// What the vehicle draws standing still, kW.
    pub idle_kw: f32,
    /// With an empty cell the drive cuts out above this speed, km/h (the
    /// game's governor), so the floor's power climbs without making the
    /// empty vehicle fast on the flat.
    pub empty_top_kmh: f32,
    /// Where the limp cap applies (FATE-97 follow-up): at the wheels, as
    /// shipped; at the engine is the first model, kept for comparison.
    #[serde(default)]
    pub cap_at: CapAt,
}

/// Where the limp cap applies.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub enum CapAt {
    /// On the power delivered at the driven wheels: plenty of torque at low
    /// speed (pulls away uphill).
    #[default]
    Wheels,
    /// On the engine's torque, at power ÷ engine speed (the first model:
    /// through a slipping clutch at launch it had almost no torque, so it
    /// could strand a vehicle uphill).
    Engine,
}

impl Default for PowerRules {
    fn default() -> Self {
        Self {
            limp_below: 0.10,
            limp_power_frac: 0.15,
            empty_power_frac: 0.03,
            idle_kw: 0.2,
            empty_top_kmh: 22.0,
            cap_at: CapAt::Wheels,
        }
    }
}

impl PowerRules {
    /// The cap on engine power at `charge_frac` of capacity, as a share of
    /// rated power, or `None` when there is none.
    pub fn power_cap(&self, charge_frac: f32) -> Option<f32> {
        if charge_frac <= 0.0 {
            Some(self.empty_power_frac)
        } else if charge_frac < self.limp_below {
            Some(self.limp_power_frac)
        } else {
            None
        }
    }

    /// Whether the vehicle limps at `charge_frac` (abilities off).
    pub fn limping(&self, charge_frac: f32) -> bool {
        charge_frac < self.limp_below
    }

    /// What the cell gives this tick, kW.
    pub fn drain_kw(&self, engine_kw: f32, ability_kw: f32) -> f32 {
        engine_kw.max(0.0) + ability_kw.max(0.0) + self.idle_kw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limp_tiers_follow_the_charge() {
        let r = PowerRules::default();
        assert_eq!(r.power_cap(0.5), None);
        assert_eq!(r.power_cap(0.10), None);
        assert_eq!(r.power_cap(0.099), Some(0.15));
        assert_eq!(r.power_cap(0.0), Some(0.03));
        assert!(r.limping(0.05) && !r.limping(0.2));
        assert!((r.drain_kw(10.0, 2.0) - 12.2).abs() < 1e-6);
        // Engine braking gives nothing back.
        assert!((r.drain_kw(-5.0, 0.0) - 0.2).abs() < 1e-6);
    }
}
