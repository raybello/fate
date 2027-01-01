//! Weather of the open world (FATE-160): the schedule and its parameters
//! (`data/weather.ron`). Dust storms over the wasteland biomes, light rain
//! over the plains, and clear spells between, drawn from the world seed.
//!
//! Weather is the client's alone and only changes how the world looks, so
//! it never reaches the simulation and no replay or golden moves. This
//! crate holds the data (parsed natively, generated as code on wasm32 like
//! the ambient life) and the schedule, a pure function of the seed, the time
//! and the biome, so every client of a match sees the same weather when
//! they share the clock.

use std::sync::OnceLock;

use fate_core::Vec2;
use serde::Deserialize;

use crate::worldgen::Biome;

/// `dust` in `data/weather.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DustStormParams {
    /// Distance fog added at full strength, per metre.
    pub fog_per_m: f32,
    /// Sky and fog colour of the storm, linear RGB.
    pub color: Vec<f32>,
    /// How much of the sun the dust takes at full strength, 0 to 1.
    pub sun_dim: f32,
    /// Tint handed to the colour grade at full strength, linear RGB.
    pub grade: Vec<f32>,
    /// Wind speed, m/s.
    pub wind_mps: f32,
    /// Big soft dust puffs per second.
    pub puffs_per_s: f32,
    /// Puff size range, m.
    pub puff_size_m: Vec<f32>,
    /// Puff lifetime range, s.
    pub puff_life_s: Vec<f32>,
    /// Puff colour, linear RGBA.
    pub puff_color: Vec<f32>,
    /// Fine grit streaks per second.
    pub streaks_per_s: f32,
    /// Streak size range, m.
    pub streak_size_m: Vec<f32>,
    /// Streak lifetime range, s.
    pub streak_life_s: Vec<f32>,
    /// Streak colour, linear RGBA.
    pub streak_color: Vec<f32>,
    /// Around the camera, m.
    pub radius_m: f32,
    /// Up to this above the ground, m.
    pub height_m: f32,
}

/// `rain` in `data/weather.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RainParams {
    /// How far the sky greys towards `cloud` at full strength, 0 to 1.
    pub overcast: f32,
    /// Cloud colour, linear RGB.
    pub cloud: Vec<f32>,
    /// How much of the sun the clouds take at full strength.
    pub sun_dim: f32,
    /// Distance fog added at full strength, per metre.
    pub fog_per_m: f32,
    /// Tint handed to the colour grade at full strength, linear RGB.
    pub grade: Vec<f32>,
    /// How fast the drops fall, m/s.
    pub fall_mps: f32,
    /// Drops per second at full strength.
    pub drops_per_s: f32,
    /// Drop streak width range, m.
    pub drop_size_m: Vec<f32>,
    /// Drop lifetime range, s.
    pub drop_life_s: Vec<f32>,
    /// Drop colour, linear RGBA.
    pub drop_color: Vec<f32>,
    /// Around the camera, m.
    pub radius_m: f32,
    /// Drops start up to this above the ground, m.
    pub height_m: f32,
    /// Seconds of full rain to soak dry ground.
    pub wet_in_s: f32,
    /// Seconds for soaked ground to dry.
    pub dry_s: f32,
    /// Wetness from which puddles form, 0 to 1.
    pub puddle_from: f32,
    /// Share of flat ground under puddles at full wetness, 0 to 1.
    pub puddles: f32,
}

/// `data/weather.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeatherParams {
    /// Format version (1).
    pub version: u32,
    /// Length of one schedule slot, s.
    pub slot_s: f32,
    /// Ramp in and out at a slot's ends, s.
    pub ramp_s: f32,
    /// Weakest weather a slot draws, 0 to 1 (the strongest is 1).
    pub min_strength: f32,
    /// How long the client takes to ease to a new state, s.
    pub follow_s: f32,
    /// Weights [clear, dust, rain] over the plains.
    pub plains: Vec<f32>,
    /// Over rocky hills.
    pub rocky: Vec<f32>,
    /// Over mesas.
    pub mesa: Vec<f32>,
    /// Most of the particle pool the weather may hold, 0 to 1.
    pub max_pool_share: f32,
    /// Dust storms.
    pub dust: DustStormParams,
    /// Light rain.
    pub rain: RainParams,
}

impl WeatherParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: WeatherParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        for (name, c, n) in [
            ("plains", &p.plains, 3),
            ("rocky", &p.rocky, 3),
            ("mesa", &p.mesa, 3),
            ("dust.color", &p.dust.color, 3),
            ("dust.grade", &p.dust.grade, 3),
            ("dust.puff_size_m", &p.dust.puff_size_m, 2),
            ("dust.puff_life_s", &p.dust.puff_life_s, 2),
            ("dust.puff_color", &p.dust.puff_color, 4),
            ("dust.streak_size_m", &p.dust.streak_size_m, 2),
            ("dust.streak_life_s", &p.dust.streak_life_s, 2),
            ("dust.streak_color", &p.dust.streak_color, 4),
            ("rain.cloud", &p.rain.cloud, 3),
            ("rain.grade", &p.rain.grade, 3),
            ("rain.drop_size_m", &p.rain.drop_size_m, 2),
            ("rain.drop_life_s", &p.rain.drop_life_s, 2),
            ("rain.drop_color", &p.rain.drop_color, 4),
        ] {
            if c.len() != n {
                return Err(format!("{name}: {n} values expected"));
            }
        }
        for (name, w) in [
            ("plains", &p.plains),
            ("rocky", &p.rocky),
            ("mesa", &p.mesa),
        ] {
            if w.iter().any(|x| *x < 0.0) || w.iter().sum::<f32>() <= 0.0 {
                return Err(format!(
                    "{name}: weights must be non-negative, not all zero"
                ));
            }
        }
        if p.slot_s <= 0.0 || p.ramp_s < 0.0 || 2.0 * p.ramp_s > p.slot_s {
            return Err("slot_s must be positive and at least twice ramp_s".into());
        }
        if !(0.0..=1.0).contains(&p.min_strength) || !(0.0..=1.0).contains(&p.max_pool_share) {
            return Err("min_strength and max_pool_share must be in 0..=1".into());
        }
        if p.rain.wet_in_s <= 0.0 || p.rain.dry_s <= 0.0 || p.follow_s <= 0.0 {
            return Err("wet_in_s, dry_s and follow_s must be positive".into());
        }
        Ok(p)
    }

    /// The compiled-in file (generated as code on wasm32).
    pub fn builtin() -> &'static WeatherParams {
        static P: OnceLock<WeatherParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                WeatherParams::parse(include_str!("../../../data/weather.ron"))
                    .expect("data/weather.ron is valid")
            }
        })
    }

    /// The weights [clear, dust, rain] of `biome`.
    pub fn weights(&self, biome: Biome) -> &[f32] {
        match biome {
            Biome::Plains => &self.plains,
            Biome::RockyHills => &self.rocky,
            Biome::Mesa => &self.mesa,
        }
    }
}

/// `data/weather.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> WeatherParams {
    include!(concat!(env!("OUT_DIR"), "/weather_data.rs"))
}

/// What a slot holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum WeatherKind {
    /// Nothing falls or blows.
    Clear,
    /// A dust storm.
    Dust,
    /// Light rain.
    Rain,
}

impl WeatherKind {
    /// Parses `clear`, `dust` or `rain`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "clear" => Some(Self::Clear),
            "dust" => Some(Self::Dust),
            "rain" => Some(Self::Rain),
            _ => None,
        }
    }
}

/// The weather at one place and time.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Sky {
    /// Dust storm strength, 0 to 1.
    pub dust: f32,
    /// Rain strength, 0 to 1.
    pub rain: f32,
    /// Unit wind direction on the ground plane (x, z).
    pub wind: Vec2,
}

impl Sky {
    /// No weather, with the wind along +X.
    pub const CLEAR: Sky = Sky {
        dust: 0.0,
        rain: 0.0,
        wind: Vec2::X,
    };
}

/// A 64-bit mix (splitmix64's finaliser) to a 0..1 value.
fn unit(seed: u64, slot: i64, salt: u64) -> f32 {
    let mut h = seed
        ^ (slot as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ salt.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// The kind `biome` makes of a slot's draw `u` (0..1).
pub fn kind_of(p: &WeatherParams, biome: Biome, u: f32) -> WeatherKind {
    let w = p.weights(biome);
    let total: f32 = w.iter().sum();
    let x = u * total;
    if x < w[0] {
        WeatherKind::Clear
    } else if x < w[0] + w[1] {
        WeatherKind::Dust
    } else {
        WeatherKind::Rain
    }
}

/// The scheduled weather of the world `seed` at `t_s` seconds on its clock,
/// over `biome`.
pub fn sky_at(p: &WeatherParams, seed: u64, t_s: f64, biome: Biome) -> Sky {
    let (slot_s, ramp_s) = (f64::from(p.slot_s), f64::from(p.ramp_s));
    let slot = (t_s / slot_s).floor() as i64;
    let at = t_s - slot as f64 * slot_s;
    let kind = kind_of(p, biome, unit(seed, slot, 1));
    let strength = p.min_strength + (1.0 - p.min_strength) * unit(seed, slot, 2);
    let ramp = if ramp_s > 0.0 {
        let r = (at.min(slot_s - at) / ramp_s).clamp(0.0, 1.0) as f32;
        r * r * (3.0 - 2.0 * r)
    } else {
        1.0
    };
    let a = unit(seed, slot, 3) * core::f32::consts::TAU;
    let s = strength * ramp;
    Sky {
        dust: if kind == WeatherKind::Dust { s } else { 0.0 },
        rain: if kind == WeatherKind::Rain { s } else { 0.0 },
        wind: Vec2::new(libm::cosf(a), libm::sinf(a)),
    }
}

/// The first slot at or after `from_s` whose weather over `biome` is
/// `kind`, as the time its weather is full (past the ramp), within `slots`
/// slots. For captures and tests.
pub fn next_of(
    p: &WeatherParams,
    seed: u64,
    from_s: f64,
    biome: Biome,
    kind: WeatherKind,
    slots: u32,
) -> Option<f64> {
    let slot_s = f64::from(p.slot_s);
    let first = (from_s / slot_s).floor() as i64;
    (first..first + i64::from(slots))
        .find(|&k| kind_of(p, biome, unit(seed, k, 1)) == kind)
        .map(|k| (k as f64 + 0.5) * slot_s)
}

/// Wetness one step later: rain soaks the ground over `wet_in_s` (faster
/// the harder it rains), and it dries over `dry_s`.
pub fn soak(p: &RainParams, wet: f32, rain: f32, dt: f32) -> f32 {
    if rain > 0.0 {
        (wet + rain * dt / p.wet_in_s).min(rain.max(wet))
    } else {
        (wet - dt / p.dry_s).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), WeatherParams::builtin());
    }

    #[test]
    fn the_schedule_is_a_function_of_the_seed() {
        let p = WeatherParams::builtin();
        for t in [0.0, 12.5, 400.0, 9_000.0] {
            for b in [Biome::Plains, Biome::RockyHills, Biome::Mesa] {
                assert_eq!(sky_at(p, 26, t, b), sky_at(p, 26, t, b));
            }
        }
        // Another seed gives another schedule somewhere in a day.
        let differs = (0..200).any(|k| {
            let t = k as f64 * f64::from(p.slot_s) + 70.0;
            sky_at(p, 26, t, Biome::Mesa) != sky_at(p, 27, t, Biome::Mesa)
        });
        assert!(differs);
    }

    #[test]
    fn dust_only_where_the_biome_allows_and_every_kind_comes() {
        let p = WeatherParams::builtin();
        let mut seen = [[0u32; 3]; 3];
        for k in 0..2_000 {
            let t = (k as f64 + 0.5) * f64::from(p.slot_s);
            for (i, b) in [Biome::Plains, Biome::RockyHills, Biome::Mesa]
                .into_iter()
                .enumerate()
            {
                let s = sky_at(p, 7, t, b);
                assert!((0.0..=1.0).contains(&s.dust) && (0.0..=1.0).contains(&s.rain));
                assert!(s.dust == 0.0 || s.rain == 0.0);
                assert!((s.wind.length() - 1.0).abs() < 1e-4);
                let kind = if s.dust > 0.0 {
                    1
                } else if s.rain > 0.0 {
                    2
                } else {
                    0
                };
                seen[i][kind] += 1;
            }
        }
        // The plains never storm; the mesas storm most.
        assert_eq!(seen[0][1], 0);
        assert!(seen[2][1] > seen[1][1] && seen[1][1] > 0);
        assert!(seen[0][2] > seen[2][2]);
        for s in seen {
            assert!(s[0] > 0);
        }
    }

    #[test]
    fn slots_ramp_in_and_out() {
        let p = WeatherParams::builtin();
        let t = next_of(p, 3, 0.0, Biome::Mesa, WeatherKind::Dust, 100).unwrap();
        let mid = sky_at(p, 3, t, Biome::Mesa);
        assert!(mid.dust >= p.min_strength);
        let start = t - f64::from(p.slot_s) * 0.5;
        assert_eq!(sky_at(p, 3, start, Biome::Mesa).dust, 0.0);
        let early = sky_at(p, 3, start + f64::from(p.ramp_s) * 0.5, Biome::Mesa).dust;
        assert!(early > 0.0 && early < mid.dust);
    }

    #[test]
    fn rain_soaks_and_the_ground_dries() {
        let r = &WeatherParams::builtin().rain;
        let mut wet = 0.0;
        for _ in 0..(r.wet_in_s as usize * 2) {
            wet = soak(r, wet, 1.0, 1.0);
        }
        assert_eq!(wet, 1.0);
        // Light rain never soaks past its own strength.
        assert!(soak(r, 0.2, 0.3, 100.0) <= 0.3);
        let mut t = 0.0;
        while wet > 0.0 {
            wet = soak(r, wet, 0.0, 1.0);
            t += 1.0;
        }
        assert!((t - r.dry_s).abs() <= 1.0);
    }
}
