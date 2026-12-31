//! The protocol's numbers, from `data/net.ron` (balance and wire numbers
//! live in data, never in code).

use serde::{Deserialize, Serialize};

/// `data/net.ron`, built in.
pub const NET_FILE: (&str, &str) = ("data/net.ron", include_str!("../../../data/net.ron"));

/// Position quantisation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionQuant {
    /// Bits per axis of the chunk-local offset at `step_mm`.
    pub bits: u32,
    /// Step near the client, mm.
    pub step_mm: u32,
    /// Distance from the client beyond which `far_step_mm` applies, m.
    pub far_m: f32,
    /// Step far from the client, mm (a power of two times `step_mm`).
    pub far_step_mm: u32,
    /// Bits per axis of the reference chunk coordinate.
    pub chunk_bits: u32,
}

/// Rotation quantisation (smallest three).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotationQuant {
    /// Bits per component.
    pub component_bits: u32,
}

/// A signed fixed-point vector field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VectorQuant {
    /// Bits per axis.
    pub bits: u32,
    /// Units per step.
    pub step: f32,
}

/// Wheel quantisation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WheelQuant {
    /// Wheels a record can carry.
    pub max_wheels: u32,
    /// Bits of the spin angle over one turn.
    pub spin_bits: u32,
    /// Bits of the steer angle over ±`steer_max_rad`.
    pub steer_bits: u32,
    /// Steer range, rad.
    pub steer_max_rad: f32,
    /// Bits of the spring compression over 0..=`suspension_max_m`.
    pub suspension_bits: u32,
    /// Top of the compression range, m.
    pub suspension_max_m: f32,
}

/// Engine quantisation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineQuant {
    /// Bits of the rpm over 0..=`rpm_max`.
    pub rpm_bits: u32,
    /// Top of the rpm range.
    pub rpm_max: f32,
    /// Bits of the gear (sent as gear + 1, so reverse is 0).
    pub gear_bits: u32,
}

/// Part state quantisation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartsQuant {
    /// Bits of the detached-parts mask.
    pub mask_bits: u32,
    /// Vital parts a record can carry.
    pub max_vital: u32,
    /// Bits of each vital part's health over 0..=1.
    pub vital_health_bits: u32,
}

/// One record detail level: which sections a record carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetailLevel {
    /// Name, for docs and logs.
    pub name: String,
    /// Used for entities up to this far from the client, m.
    pub within_m: f32,
    /// Linear and angular velocity.
    pub velocity: bool,
    /// Wheel states (vehicles).
    pub wheels: bool,
    /// Engine rpm and gear (vehicles).
    pub engine: bool,
    /// Detached-parts mask and vital-part health (vehicles).
    pub parts: bool,
    /// Sent on one snapshot in this many (tier 3's low rate, FATE-58).
    #[serde(default = "one")]
    pub every_snapshots: u32,
}

fn one() -> u32 {
    1
}

/// Priority weight per entity class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassWeights {
    /// Vehicles.
    pub vehicle: f32,
    /// Drones.
    pub drone: f32,
    /// Projectiles.
    pub projectile: f32,
    /// Loose cargo.
    pub cargo: f32,
    /// Detached parts.
    pub debris: f32,
}

/// The priority accumulator's terms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriorityConfig {
    /// Distance at which priority halves, m.
    pub distance_m: f32,
    /// Speed at which priority doubles, m/s.
    pub speed_ms: f32,
    /// Weight per class.
    pub weights: ClassWeights,
}

/// Everything in `data/net.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetConfig {
    /// Largest datagram payload, bytes.
    pub datagram_bytes: usize,
    /// Ticks between snapshots.
    pub snapshot_every_ticks: u32,
    /// Ticks between OwnVehicleState messages.
    pub own_state_every_ticks: u32,
    /// A chassis whose velocity changes by more than this between two
    /// snapshots, m/s, took a hit from outside (a round, a ram, a blast):
    /// its player gets an OwnVehicleState with the next snapshot instead of
    /// at the next slot (FATE-57).
    pub own_state_jolt_mps: f32,
    /// Sent snapshots kept per client.
    pub baseline_ring: usize,
    /// Without an ack this recent, send a full snapshot.
    pub full_after_ticks: u32,
    /// Datagrams a full snapshot may take.
    pub burst_datagrams: u32,
    /// InputFrames repeated in every input packet.
    pub input_redundancy: u32,
    /// Interest radius, m.
    pub interest_m: f32,
    /// Position quantisation.
    pub position: PositionQuant,
    /// Rotation quantisation.
    pub rotation: RotationQuant,
    /// Linear velocity quantisation.
    pub linear_velocity: VectorQuant,
    /// Angular velocity quantisation.
    pub angular_velocity: VectorQuant,
    /// Wheel quantisation.
    pub wheel: WheelQuant,
    /// Engine quantisation.
    pub engine: EngineQuant,
    /// Part state quantisation.
    pub parts: PartsQuant,
    /// Record detail levels, nearest first.
    pub detail: Vec<DetailLevel>,
    /// Priority accumulator.
    pub priority: PriorityConfig,
}

/// The largest wheel and vital-part counts any config may ask for (the
/// fixed arrays in a record).
pub const MAX_WHEELS: usize = 10;
/// See [`MAX_WHEELS`].
pub const MAX_VITAL: usize = 8;

impl NetConfig {
    /// Whether a snapshot at `tick` carries an OwnVehicleState: at every
    /// `own_state_every_ticks`, and early when the chassis velocity went
    /// from `before` (the last snapshot's) to `now` with a jolt.
    pub fn own_state_due(&self, tick: u32, before: Option<glam::Vec3>, now: glam::Vec3) -> bool {
        tick.is_multiple_of(self.own_state_every_ticks)
            || before.is_some_and(|b| (now - b).length() > self.own_state_jolt_mps)
    }

    /// Parses and checks a config.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        c.validate()?;
        Ok(c)
    }

    /// The built-in `data/net.ron`.
    pub fn builtin() -> Self {
        Self::from_ron(NET_FILE.1).expect("data/net.ron is valid")
    }

    fn validate(&self) -> Result<(), String> {
        let p = &self.position;
        let check = |ok: bool, what: &str| if ok { Ok(()) } else { Err(what.to_string()) };
        check((2..=16).contains(&p.bits), "position.bits must be 2..=16")?;
        check(p.step_mm == 1, "position.step_mm must be 1")?;
        check(
            p.far_step_mm.is_power_of_two() && p.far_step_mm < 1 << (p.bits - 1),
            "position.far_step_mm must be a small power of two",
        )?;
        check(
            (2..=16).contains(&p.chunk_bits),
            "position.chunk_bits must be 2..=16",
        )?;
        check(
            (2..=15).contains(&self.rotation.component_bits),
            "rotation.component_bits must be 2..=15",
        )?;
        for (v, n) in [
            (&self.linear_velocity, "linear_velocity"),
            (&self.angular_velocity, "angular_velocity"),
        ] {
            check((2..=16).contains(&v.bits) && v.step > 0.0, n)?;
        }
        let w = &self.wheel;
        check(
            w.max_wheels as usize <= MAX_WHEELS,
            "wheel.max_wheels too large",
        )?;
        for b in [w.spin_bits, w.steer_bits, w.suspension_bits] {
            check((2..=16).contains(&b), "wheel bits must be 2..=16")?;
        }
        let e = &self.engine;
        check(
            (1..=16).contains(&e.rpm_bits) && (1..=8).contains(&e.gear_bits),
            "engine bits",
        )?;
        let pq = &self.parts;
        check(
            (1..=32).contains(&pq.mask_bits),
            "parts.mask_bits must be 1..=32",
        )?;
        check(
            pq.max_vital as usize <= MAX_VITAL,
            "parts.max_vital too large",
        )?;
        check(
            (1..=8).contains(&pq.vital_health_bits),
            "parts.vital_health_bits",
        )?;
        check(
            (1..=4).contains(&self.detail.len()),
            "detail needs 1 to 4 levels (2 bits on the wire)",
        )?;
        check(
            self.detail
                .windows(2)
                .all(|d| d[0].within_m < d[1].within_m),
            "detail levels must be nearest first",
        )?;
        check(
            self.datagram_bytes >= 64 && self.burst_datagrams >= 1 && self.burst_datagrams <= 4,
            "datagram_bytes ≥ 64 and burst_datagrams 1..=4",
        )?;
        check(
            self.baseline_ring >= 2 && self.input_redundancy >= 1 && self.input_redundancy <= 8,
            "baseline_ring ≥ 2 and input_redundancy 1..=8",
        )?;
        Ok(())
    }

    /// The detail level for an entity `d` metres from the client.
    pub fn detail_for(&self, d: f32) -> u8 {
        self.detail
            .iter()
            .position(|l| d <= l.within_m)
            .unwrap_or(self.detail.len() - 1) as u8
    }

    /// The detail level the client's own vehicle always gets.
    pub const FULL: u8 = 0;

    /// Bits of a detail index on the wire.
    pub fn detail_bits(&self) -> u32 {
        2
    }

    /// The wire hash of this config: changes whenever any number in it does.
    /// Part of the build hash in Join.
    pub fn wire_hash(&self) -> u64 {
        // bincode, not RON: the browser client then links no RON
        // serialiser (FATE-57, the wasm budget). Any field change still
        // changes the hash.
        let bytes = bincode::serde::encode_to_vec(self, bincode::config::standard())
            .expect("config serialises");
        xxhash_rust::xxh3::xxh3_64(&bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_config_parses_and_follows_07b() {
        let c = NetConfig::builtin();
        assert_eq!(c.datagram_bytes, 1200);
        assert_eq!(c.baseline_ring, 32);
        assert_eq!(c.position.bits, 16);
        assert_eq!(c.input_redundancy, 8);
        assert_eq!(c.detail_for(10.0), 0);
        assert_eq!(c.detail_for(300.0), 1);
        assert_eq!(c.detail_for(5000.0), 2);
    }

    #[test]
    fn the_wire_hash_follows_every_number() {
        let a = NetConfig::builtin();
        let mut b = a.clone();
        assert_eq!(a.wire_hash(), b.wire_hash());
        b.wheel.spin_bits = 7;
        assert_ne!(a.wire_hash(), b.wire_hash());
    }

    #[test]
    fn bad_configs_are_refused() {
        let mut text = NET_FILE
            .1
            .replace("component_bits: 12", "component_bits: 40");
        assert!(NetConfig::from_ron(&text).is_err());
        text = NET_FILE.1.replace("max_wheels: 10", "max_wheels: 30");
        assert!(NetConfig::from_ron(&text).is_err());
    }
}
