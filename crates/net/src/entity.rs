//! Entity records: the physical [`EntityState`] a server reads from the
//! simulation, and the quantised [`NetEntity`] that goes on the wire.
//!
//! Every comparison and delta works on [`NetEntity`], whose fields are the
//! exact integers the client decodes, so the server's copy of what a client
//! holds is bit-identical to the client's.

use fate_core::{CHUNK_SIZE, Quat, Vec3, WorldPos};
use glam::I64Vec3;

use crate::DecodeError;
use crate::bits::{BitReader, BitWriter};
use crate::config::{MAX_VITAL, MAX_WHEELS, NetConfig};

/// A replicated object's identity on the network: never reused in a match.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct NetId(pub u32);

/// What a record describes (3 bits on the wire).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// An assembled vehicle.
    #[default]
    Vehicle = 0,
    /// A Hollow drone.
    Drone = 1,
    /// A round in flight.
    Projectile = 2,
    /// A cargo item.
    Cargo = 3,
    /// A detached part.
    Debris = 4,
}

impl EntityKind {
    /// Every kind, in wire order.
    pub const ALL: [EntityKind; 5] = [
        Self::Vehicle,
        Self::Drone,
        Self::Projectile,
        Self::Cargo,
        Self::Debris,
    ];

    fn from_bits(v: u32) -> Result<Self, DecodeError> {
        Self::ALL
            .get(v as usize)
            .copied()
            .ok_or(DecodeError::Invalid("entity kind"))
    }

    /// The class weight of the priority accumulator.
    pub fn weight(self, cfg: &NetConfig) -> f32 {
        let w = &cfg.priority.weights;
        match self {
            Self::Vehicle => w.vehicle,
            Self::Drone => w.drone,
            Self::Projectile => w.projectile,
            Self::Cargo => w.cargo,
            Self::Debris => w.debris,
        }
    }
}

/// One wheel, relative to its vehicle.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct WheelState {
    /// Rotation about its axle, rad.
    pub spin: f32,
    /// Steer angle, rad.
    pub steer: f32,
    /// Spring compression from rest, m.
    pub compression_m: f32,
}

/// An object's state in physical units, as the server reads it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EntityState {
    /// Identity.
    pub id: NetId,
    /// Class.
    pub kind: EntityKind,
    /// Absolute position.
    pub pos: WorldPos,
    /// Orientation.
    pub rot: Quat,
    /// Linear velocity, m/s.
    pub lin_vel: Vec3,
    /// Angular velocity, rad/s.
    pub ang_vel: Vec3,
    /// Wheels in use in `wheels`.
    pub wheel_count: u8,
    /// Wheels (vehicles).
    pub wheels: [WheelState; MAX_WHEELS],
    /// Engine speed, rpm.
    pub rpm: f32,
    /// Gear: −1 reverse, 0 neutral, 1.. forward.
    pub gear: i8,
    /// Bit `i` set: part `i` has come off.
    pub detached: u32,
    /// Vital parts in use in `vital_health`.
    pub vital_count: u8,
    /// Vital part health, 0 to 1.
    pub vital_health: [f32; MAX_VITAL],
}

impl Default for EntityState {
    fn default() -> Self {
        Self {
            id: NetId(0),
            kind: EntityKind::Vehicle,
            pos: WorldPos::default(),
            rot: Quat::IDENTITY,
            lin_vel: Vec3::ZERO,
            ang_vel: Vec3::ZERO,
            wheel_count: 0,
            wheels: [WheelState::default(); MAX_WHEELS],
            rpm: 0.0,
            gear: 0,
            detached: 0,
            vital_count: 0,
            vital_health: [0.0; MAX_VITAL],
        }
    }
}

/// A smallest-three rotation: the index of the dropped (largest)
/// component, which is made positive, and the other three.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct QRot {
    /// Index of the largest component (x, y, z, w).
    pub largest: u8,
    /// The other three, in order, as signed fixed point over ±1/√2.
    pub c: [i16; 3],
}

/// One quantised linear velocity axis.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum QVel {
    /// Steps of `linear_velocity.step`.
    Steps(i16),
    /// Out of range: the f32 bits.
    Raw(u32),
}

impl Default for QVel {
    fn default() -> Self {
        Self::Steps(0)
    }
}

/// One quantised wheel.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct QWheel {
    /// Spin angle in 1/2^spin_bits turns.
    pub spin: u16,
    /// Steer in steps of steer_max / (2^(steer_bits−1) − 1).
    pub steer: i16,
    /// Compression in steps of suspension_max_m / (2^suspension_bits − 1).
    pub compression: u16,
}

/// A quantised record: the exact values a client decodes.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct NetEntity {
    /// Identity.
    pub id: NetId,
    /// Class.
    pub kind: EntityKind,
    /// Detail level, an index into `NetConfig::detail`.
    pub detail: u8,
    /// Absolute position, mm.
    pub pos_mm: [i64; 3],
    /// The chunk the wire position is relative to.
    pub ref_chunk: [i16; 3],
    /// Orientation.
    pub rot: QRot,
    /// Linear velocity.
    pub vel: [QVel; 3],
    /// Angular velocity, steps.
    pub ang: [i16; 3],
    /// Wheels in use.
    pub wheel_count: u8,
    /// Wheels; unused slots stay default.
    pub wheels: [QWheel; MAX_WHEELS],
    /// Engine rpm, steps.
    pub rpm: u16,
    /// Gear + 1.
    pub gear: u8,
    /// Detached-parts mask.
    pub detached: u32,
    /// Vital parts in use.
    pub vital_count: u8,
    /// Vital part health, steps; unused slots stay 0.
    pub vital: [u8; MAX_VITAL],
}

const CHUNK_MM: i64 = (CHUNK_SIZE as i64) * 1000;

fn smax(bits: u32) -> i32 {
    (1 << (bits - 1)) - 1
}

fn umax(bits: u32) -> u32 {
    if bits >= 32 {
        u32::MAX
    } else {
        (1 << bits) - 1
    }
}

/// Rounds `a / b` to the nearest integer, halves away from zero.
fn div_round(a: i64, b: i64) -> i64 {
    if a >= 0 {
        (a + b / 2).div_euclid(b)
    } else {
        -((-a + b / 2).div_euclid(b))
    }
}

/// How a position axis is sent at one detail level.
#[derive(Copy, Clone, Debug)]
struct PosLane {
    step_mm: i64,
    bits: u32,
}

impl PosLane {
    fn for_detail(cfg: &NetConfig, detail: u8) -> Self {
        let p = &cfg.position;
        let far = cfg
            .detail
            .get(usize::from(detail))
            .is_some_and(|l| l.within_m > p.far_m);
        if far {
            Self {
                step_mm: i64::from(p.far_step_mm),
                bits: p.bits - p.far_step_mm.trailing_zeros(),
            }
        } else {
            Self {
                step_mm: 1,
                bits: p.bits,
            }
        }
    }

    /// Largest offset this lane holds, mm.
    fn reach_mm(self) -> i64 {
        i64::from(smax(self.bits)) * self.step_mm
    }
}

/// Is a position class of `kind` a vehicle (wheels, engine, parts)?
fn is_vehicle(kind: EntityKind) -> bool {
    kind == EntityKind::Vehicle
}

impl NetEntity {
    /// Quantises a physical state at full detail. The reference chunk is the
    /// one nearest the position; [`NetEntity::prepare`] picks the one a
    /// client should get.
    pub fn quantise(s: &EntityState, cfg: &NetConfig) -> Self {
        let mut e = Self {
            id: s.id,
            kind: s.kind,
            detail: NetConfig::FULL,
            ..Default::default()
        };
        for a in 0..3 {
            let local_mm = (f64::from(s.pos.local[a]) * 1000.0).round() as i64;
            e.pos_mm[a] = s.pos.chunk[a].saturating_mul(CHUNK_MM) + local_mm;
        }
        e.ref_chunk = nearest_chunk(e.pos_mm, cfg);
        e.rot = quantise_rot(s.rot, cfg.rotation.component_bits);
        let lv = &cfg.linear_velocity;
        for a in 0..3 {
            let v = s.lin_vel[a];
            let steps = (v / lv.step).round();
            let lim = smax(lv.bits) as f32;
            e.vel[a] = if v.is_finite() && steps.abs() <= lim {
                QVel::Steps(steps as i16)
            } else if v.is_finite() {
                QVel::Raw(v.to_bits())
            } else {
                QVel::Steps(0)
            };
        }
        let av = &cfg.angular_velocity;
        let alim = smax(av.bits) as f32;
        for a in 0..3 {
            e.ang[a] = finite(s.ang_vel[a] / av.step).round().clamp(-alim, alim) as i16;
        }
        if is_vehicle(s.kind) {
            let w = &cfg.wheel;
            e.wheel_count = s.wheel_count.min(w.max_wheels as u8);
            let turn = core::f32::consts::TAU;
            let spin_steps = (1u32 << w.spin_bits) as f32;
            let steer_lim = smax(w.steer_bits) as f32;
            let susp_lim = umax(w.suspension_bits) as f32;
            for i in 0..usize::from(e.wheel_count) {
                let ws = &s.wheels[i];
                let frac = finite(ws.spin).rem_euclid(turn) / turn;
                e.wheels[i] = QWheel {
                    spin: ((frac * spin_steps).round() as u32 % (1 << w.spin_bits)) as u16,
                    steer: (finite(ws.steer) / w.steer_max_rad * steer_lim)
                        .round()
                        .clamp(-steer_lim, steer_lim) as i16,
                    compression: (finite(ws.compression_m) / w.suspension_max_m * susp_lim)
                        .round()
                        .clamp(0.0, susp_lim) as u16,
                };
            }
            let en = &cfg.engine;
            let rpm_lim = umax(en.rpm_bits) as f32;
            e.rpm = (finite(s.rpm) / en.rpm_max * rpm_lim)
                .round()
                .clamp(0.0, rpm_lim) as u16;
            e.gear = (i32::from(s.gear) + 1).clamp(0, umax(en.gear_bits) as i32) as u8;
            let p = &cfg.parts;
            e.detached = s.detached & umax(p.mask_bits);
            e.vital_count = s.vital_count.min(p.max_vital as u8);
            let hlim = umax(p.vital_health_bits) as f32;
            for i in 0..usize::from(e.vital_count) {
                e.vital[i] = (finite(s.vital_health[i]) * hlim).round().clamp(0.0, hlim) as u8;
            }
        }
        e
    }

    /// The record a client gets at `detail`, against what it already holds
    /// (`base`, `None` for a new entity): sections the level leaves out keep
    /// the client's values, a far level rounds the position to its step,
    /// and the reference chunk stays put while the position is in its
    /// reach.
    pub fn prepare(&self, cfg: &NetConfig, detail: u8, base: Option<&NetEntity>) -> NetEntity {
        let blank = NetEntity {
            id: self.id,
            kind: self.kind,
            ..Default::default()
        };
        let b = base.unwrap_or(&blank);
        let mut e = *self;
        e.detail = detail;
        let lane = PosLane::for_detail(cfg, detail);
        let fits = |c: [i16; 3]| {
            (0..3).all(|a| {
                (e.pos_mm[a] - i64::from(c[a]) * CHUNK_MM).abs() <= lane.reach_mm() - lane.step_mm
            })
        };
        e.ref_chunk = if base.is_some() && fits(b.ref_chunk) {
            b.ref_chunk
        } else {
            nearest_chunk(e.pos_mm, cfg)
        };
        if lane.step_mm > 1 {
            for a in 0..3 {
                let origin = i64::from(e.ref_chunk[a]) * CHUNK_MM;
                let q = div_round(e.pos_mm[a] - origin, lane.step_mm)
                    .clamp(-i64::from(smax(lane.bits)), i64::from(smax(lane.bits)));
                e.pos_mm[a] = origin + q * lane.step_mm;
            }
        } else {
            for a in 0..3 {
                let origin = i64::from(e.ref_chunk[a]) * CHUNK_MM;
                let r = i64::from(smax(lane.bits));
                e.pos_mm[a] = origin + (e.pos_mm[a] - origin).clamp(-r, r);
            }
        }
        let level = &cfg.detail[usize::from(detail).min(cfg.detail.len() - 1)];
        if !level.velocity {
            e.vel = b.vel;
            e.ang = b.ang;
        }
        if !is_vehicle(e.kind) || !level.wheels {
            e.wheel_count = b.wheel_count;
            e.wheels = b.wheels;
        }
        if !is_vehicle(e.kind) || !level.engine {
            e.rpm = b.rpm;
            e.gear = b.gear;
        }
        if !is_vehicle(e.kind) || !level.parts {
            e.detached = b.detached;
            e.vital_count = b.vital_count;
            e.vital = b.vital;
        }
        e
    }

    /// Back to physical units.
    pub fn dequantise(&self, cfg: &NetConfig) -> EntityState {
        let mut s = EntityState {
            id: self.id,
            kind: self.kind,
            ..Default::default()
        };
        let chunk = I64Vec3::new(
            self.pos_mm[0].div_euclid(CHUNK_MM),
            self.pos_mm[1].div_euclid(CHUNK_MM),
            self.pos_mm[2].div_euclid(CHUNK_MM),
        );
        let local = Vec3::new(
            self.pos_mm[0].rem_euclid(CHUNK_MM) as f32 / 1000.0,
            self.pos_mm[1].rem_euclid(CHUNK_MM) as f32 / 1000.0,
            self.pos_mm[2].rem_euclid(CHUNK_MM) as f32 / 1000.0,
        );
        s.pos = WorldPos { chunk, local };
        s.rot = dequantise_rot(self.rot, cfg.rotation.component_bits);
        let lv = &cfg.linear_velocity;
        for a in 0..3 {
            s.lin_vel[a] = match self.vel[a] {
                QVel::Steps(n) => f32::from(n) * lv.step,
                QVel::Raw(b) => f32::from_bits(b),
            };
            s.ang_vel[a] = f32::from(self.ang[a]) * cfg.angular_velocity.step;
        }
        let w = &cfg.wheel;
        s.wheel_count = self.wheel_count;
        for i in 0..usize::from(self.wheel_count) {
            let q = self.wheels[i];
            s.wheels[i] = WheelState {
                spin: f32::from(q.spin) / (1u32 << w.spin_bits) as f32 * core::f32::consts::TAU,
                steer: f32::from(q.steer) / smax(w.steer_bits) as f32 * w.steer_max_rad,
                compression_m: f32::from(q.compression) / umax(w.suspension_bits) as f32
                    * w.suspension_max_m,
            };
        }
        let en = &cfg.engine;
        s.rpm = f32::from(self.rpm) / umax(en.rpm_bits) as f32 * en.rpm_max;
        s.gear = (i32::from(self.gear) - 1) as i8;
        s.detached = self.detached;
        s.vital_count = self.vital_count;
        for i in 0..usize::from(self.vital_count) {
            s.vital_health[i] = f32::from(self.vital[i]) / umax(cfg.parts.vital_health_bits) as f32;
        }
        s
    }

    /// Distance to a point, m (f64, so it is exact at any range that matters).
    pub fn distance_m(&self, pos_mm: [i64; 3]) -> f32 {
        let d: f64 = (0..3)
            .map(|a| {
                let v = (self.pos_mm[a] - pos_mm[a]) as f64 / 1000.0;
                v * v
            })
            .sum();
        d.sqrt() as f32
    }

    /// Speed, m/s, from the quantised velocity.
    pub fn speed(&self, cfg: &NetConfig) -> f32 {
        let s: f32 = (0..3)
            .map(|a| {
                let v = match self.vel[a] {
                    QVel::Steps(n) => f32::from(n) * cfg.linear_velocity.step,
                    QVel::Raw(b) => f32::from_bits(b),
                };
                v * v
            })
            .sum();
        s.sqrt()
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn nearest_chunk(pos_mm: [i64; 3], cfg: &NetConfig) -> [i16; 3] {
    let lim = i64::from(smax(cfg.position.chunk_bits));
    let mut c = [0i16; 3];
    for a in 0..3 {
        c[a] = (pos_mm[a] + CHUNK_MM / 2)
            .div_euclid(CHUNK_MM)
            .clamp(-lim, lim) as i16;
    }
    c
}

const INV_SQRT2: f32 = core::f32::consts::FRAC_1_SQRT_2;

/// Smallest-three quantisation.
pub fn quantise_rot(q: Quat, bits: u32) -> QRot {
    let q = if q.is_finite() && q.length_squared() > 0.0 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    let v = [q.x, q.y, q.z, q.w];
    let mut largest = 0;
    for i in 1..4 {
        if v[i].abs() > v[largest].abs() {
            largest = i;
        }
    }
    let sign = if v[largest] < 0.0 { -1.0 } else { 1.0 };
    let lim = smax(bits) as f32;
    let mut c = [0i16; 3];
    let mut j = 0;
    for (i, &x) in v.iter().enumerate() {
        if i != largest {
            c[j] = (sign * x / INV_SQRT2 * lim).round().clamp(-lim, lim) as i16;
            j += 1;
        }
    }
    QRot {
        largest: largest as u8,
        c,
    }
}

/// Back from smallest three.
pub fn dequantise_rot(r: QRot, bits: u32) -> Quat {
    let lim = smax(bits) as f32;
    let mut v = [0.0f32; 4];
    let mut sum = 0.0;
    let mut j = 0;
    for (i, slot) in v.iter_mut().enumerate() {
        if i != usize::from(r.largest) {
            let x = f32::from(r.c[j]) / lim * INV_SQRT2;
            *slot = x;
            sum += x * x;
            j += 1;
        }
    }
    v[usize::from(r.largest) & 3] = (1.0 - sum).max(0.0).sqrt();
    Quat::from_xyzw(v[0], v[1], v[2], v[3]).normalize()
}

/// Writes a record against `b`, which is what the client holds (a blank
/// record of the same id for a new entity). Only the fields that differ are
/// sent, each after a changed bit.
pub fn write_record(w: &mut BitWriter, e: &NetEntity, b: &NetEntity, new: bool, cfg: &NetConfig) {
    if new {
        w.write_bits(e.kind as u32, 3);
    }
    let changed = e.detail != b.detail;
    w.write_bool(changed);
    if changed {
        w.write_bits(u32::from(e.detail), cfg.detail_bits());
    }
    let lane = PosLane::for_detail(cfg, e.detail);
    let changed = e.pos_mm != b.pos_mm || e.ref_chunk != b.ref_chunk;
    w.write_bool(changed);
    if changed {
        let chunk = e.ref_chunk != b.ref_chunk;
        w.write_bool(chunk);
        if chunk {
            for c in e.ref_chunk {
                w.write_signed(i32::from(c), cfg.position.chunk_bits);
            }
        }
        for a in 0..3 {
            let off = e.pos_mm[a] - i64::from(e.ref_chunk[a]) * CHUNK_MM;
            w.write_signed((off / lane.step_mm) as i32, lane.bits);
        }
    }
    let changed = e.rot != b.rot;
    w.write_bool(changed);
    if changed {
        w.write_bits(u32::from(e.rot.largest), 2);
        for c in e.rot.c {
            w.write_signed(i32::from(c), cfg.rotation.component_bits);
        }
    }
    let level = &cfg.detail[usize::from(e.detail)];
    if level.velocity {
        let lv = cfg.linear_velocity.bits;
        let changed = e.vel != b.vel;
        w.write_bool(changed);
        if changed {
            for v in e.vel {
                match v {
                    QVel::Steps(n) => w.write_signed(i32::from(n), lv),
                    QVel::Raw(bits) => {
                        w.write_signed(-(1 << (lv - 1)), lv);
                        w.write_bits(bits, 32);
                    }
                }
            }
        }
        let changed = e.ang != b.ang;
        w.write_bool(changed);
        if changed {
            for v in e.ang {
                w.write_signed(i32::from(v), cfg.angular_velocity.bits);
            }
        }
    }
    if !is_vehicle(e.kind) {
        return;
    }
    let wq = &cfg.wheel;
    if level.wheels {
        let count = e.wheel_count != b.wheel_count;
        w.write_bool(count);
        if count {
            w.write_bits(u32::from(e.wheel_count), 4);
        }
        for i in 0..usize::from(e.wheel_count) {
            let (q, old) = (
                e.wheels[i],
                if count {
                    QWheel::default()
                } else {
                    b.wheels[i]
                },
            );
            let changed = q != old;
            w.write_bool(changed);
            if changed {
                w.write_bits(u32::from(q.spin), wq.spin_bits);
                w.write_signed(i32::from(q.steer), wq.steer_bits);
                w.write_bits(u32::from(q.compression), wq.suspension_bits);
            }
        }
    }
    if level.engine {
        let changed = e.rpm != b.rpm || e.gear != b.gear;
        w.write_bool(changed);
        if changed {
            w.write_bits(u32::from(e.rpm), cfg.engine.rpm_bits);
            w.write_bits(u32::from(e.gear), cfg.engine.gear_bits);
        }
    }
    if level.parts {
        let pq = &cfg.parts;
        let changed = e.detached != b.detached;
        w.write_bool(changed);
        if changed {
            w.write_bits(e.detached, pq.mask_bits);
        }
        let changed = e.vital_count != b.vital_count || e.vital != b.vital;
        w.write_bool(changed);
        if changed {
            w.write_bits(u32::from(e.vital_count), 4);
            for &h in &e.vital[..usize::from(e.vital_count)] {
                w.write_bits(u32::from(h), pq.vital_health_bits);
            }
        }
    }
}

/// Reads a record written by [`write_record`] against the same `b`.
pub fn read_record(
    r: &mut BitReader,
    id: NetId,
    b: Option<&NetEntity>,
    cfg: &NetConfig,
) -> Result<NetEntity, DecodeError> {
    let mut e = match b {
        Some(b) => *b,
        None => NetEntity {
            id,
            kind: EntityKind::from_bits(r.read_bits(3)?)?,
            ..Default::default()
        },
    };
    if r.read_bool()? {
        e.detail = r.read_bits(cfg.detail_bits())? as u8;
        if usize::from(e.detail) >= cfg.detail.len() {
            return Err(DecodeError::Invalid("detail level"));
        }
    }
    let lane = PosLane::for_detail(cfg, e.detail);
    if r.read_bool()? {
        if r.read_bool()? {
            for c in &mut e.ref_chunk {
                *c = r.read_signed(cfg.position.chunk_bits)? as i16;
            }
        }
        for a in 0..3 {
            let off = i64::from(r.read_signed(lane.bits)?) * lane.step_mm;
            e.pos_mm[a] = i64::from(e.ref_chunk[a]) * CHUNK_MM + off;
        }
    }
    if r.read_bool()? {
        e.rot.largest = r.read_bits(2)? as u8;
        for c in &mut e.rot.c {
            *c = r.read_signed(cfg.rotation.component_bits)? as i16;
        }
    }
    let level = &cfg.detail[usize::from(e.detail)];
    if level.velocity {
        let lv = cfg.linear_velocity.bits;
        if r.read_bool()? {
            for v in &mut e.vel {
                let n = r.read_signed(lv)?;
                *v = if n == -(1 << (lv - 1)) {
                    QVel::Raw(r.read_bits(32)?)
                } else {
                    QVel::Steps(n as i16)
                };
            }
        }
        if r.read_bool()? {
            for v in &mut e.ang {
                *v = r.read_signed(cfg.angular_velocity.bits)? as i16;
            }
        }
    }
    if !is_vehicle(e.kind) {
        return Ok(e);
    }
    let wq = &cfg.wheel;
    if level.wheels {
        if r.read_bool()? {
            let n = r.read_bits(4)?;
            if n > wq.max_wheels {
                return Err(DecodeError::Invalid("wheel count"));
            }
            e.wheel_count = n as u8;
            e.wheels = [QWheel::default(); MAX_WHEELS];
        }
        for i in 0..usize::from(e.wheel_count) {
            if r.read_bool()? {
                e.wheels[i] = QWheel {
                    spin: r.read_bits(wq.spin_bits)? as u16,
                    steer: r.read_signed(wq.steer_bits)? as i16,
                    compression: r.read_bits(wq.suspension_bits)? as u16,
                };
            }
        }
    }
    if level.engine && r.read_bool()? {
        e.rpm = r.read_bits(cfg.engine.rpm_bits)? as u16;
        e.gear = r.read_bits(cfg.engine.gear_bits)? as u8;
    }
    if level.parts {
        let pq = &cfg.parts;
        if r.read_bool()? {
            e.detached = r.read_bits(pq.mask_bits)?;
        }
        if r.read_bool()? {
            let n = r.read_bits(4)?;
            if n > pq.max_vital {
                return Err(DecodeError::Invalid("vital part count"));
            }
            e.vital_count = n as u8;
            e.vital = [0; MAX_VITAL];
            for h in &mut e.vital[..n as usize] {
                *h = r.read_bits(pq.vital_health_bits)? as u8;
            }
        }
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn angle_deg(a: Quat, b: Quat) -> f64 {
        let d = (f64::from(a.x) * f64::from(b.x)
            + f64::from(a.y) * f64::from(b.y)
            + f64::from(a.z) * f64::from(b.z)
            + f64::from(a.w) * f64::from(b.w))
        .abs()
        .min(1.0);
        2.0 * d.acos().to_degrees()
    }

    #[test]
    fn rotation_error_is_under_a_tenth_of_a_degree() {
        let cfg = NetConfig::builtin();
        let bits = cfg.rotation.component_bits;
        let mut rng = fate_core::rng::stream(1, 0);
        let mut worst = 0.0f64;
        use fate_core::rng::Rng;
        let mut u = || (rng.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0;
        for _ in 0..200_000 {
            let q = Quat::from_xyzw(u(), u(), u(), u());
            if q.length_squared() < 1e-6 {
                continue;
            }
            let q = q.normalize();
            let back = dequantise_rot(quantise_rot(q, bits), bits);
            worst = worst.max(angle_deg(q, back));
        }
        assert!(worst <= 0.1, "worst rotation error {worst}°");
    }

    #[test]
    fn position_error_is_half_a_step() {
        let cfg = NetConfig::builtin();
        let abs = |w: WorldPos, a: usize| w.chunk[a] as f64 * 16.0 + f64::from(w.local[a]);
        for x in [3.2104f32, 15.9996, 0.0004, 7.777, 14.802_331] {
            let s = EntityState {
                pos: WorldPos::new(I64Vec3::new(-3, 2, 1_000), Vec3::new(x, 1.0 - x / 3.0, x)),
                ..Default::default()
            };
            let q = NetEntity::quantise(&s, &cfg);
            for (detail, lim) in [(0u8, 0.0005), (1, 0.0025)] {
                let back = q.prepare(&cfg, detail, None).dequantise(&cfg);
                for a in 0..3 {
                    let d = (abs(back.pos, a) - abs(s.pos, a)).abs();
                    assert!(d <= lim + 1e-5, "x {x} axis {a} detail {detail}: {d} m");
                }
            }
        }
    }

    #[test]
    fn fast_velocities_escape_to_full_floats() {
        let cfg = NetConfig::builtin();
        let s = EntityState {
            lin_vel: Vec3::new(5.0, -55.5, 20.46),
            ..Default::default()
        };
        let q = NetEntity::quantise(&s, &cfg);
        assert!(matches!(q.vel[1], QVel::Raw(_)));
        assert!(matches!(q.vel[2], QVel::Steps(1023)));
        let back = q.dequantise(&cfg);
        assert_eq!(back.lin_vel.y, -55.5);
        assert!((back.lin_vel.x - 5.0).abs() < 0.01);
    }
}
