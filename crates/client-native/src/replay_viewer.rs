//! The replay viewer (FATE-64 part 2): `--replay <file | s3://bucket/key>`
//! opens a match replay, plays it with [`fate_replay::playback`] (the inputs,
//! terrain events and lag-compensation rewinds the server applied), and
//! draws [`fate_ui::replay`]'s panel: scrub, play at a speed, follow any
//! player, and the match's state at the tick shown.
//!
//! Scrubbing forward steps the simulation; scrubbing back rebuilds the scene
//! and steps to the tick, since a replay holds inputs, not states. Each
//! checkpoint the server stored is checked as playback passes it.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use fate_game::physics::Physics;
use fate_game::vehicle::{DriverInput, PartHealth, Vehicles};
use fate_game::weapons::Team;
use fate_render::Renderer;
use fate_replay::playback::{self, Playback};
use fate_replay::{Replay, SessionKind, s3};
use fate_sim::PhysicsWorld as _;
use fate_ui::replay::{PlayerRow, ReplayEvent, ReplayView, clock};

use crate::demo::{CameraMode, Demo, Drive};

/// An open replay and how it is being watched.
pub struct Viewer {
    /// The replay.
    pub replay: Arc<Replay>,
    /// Where it came from.
    pub source: String,
    /// Playing, not paused.
    pub playing: bool,
    /// × real time.
    pub speed: f32,
    /// The slot the camera follows.
    pub follow: Option<usize>,
    seek: Option<u32>,
}

/// The replay's bytes from a file, or from `s3://bucket/key` with the store
/// in `FATE_S3_ENDPOINT`, `FATE_S3_ACCESS_KEY` and `FATE_S3_SECRET_KEY`.
fn fetch(src: &str) -> Result<Vec<u8>> {
    if let Some((bucket, key)) = s3::parse_url(src) {
        let mut store = s3::ObjectStore::from_env().context(
            "an s3:// replay needs FATE_S3_ENDPOINT, FATE_S3_ACCESS_KEY and FATE_S3_SECRET_KEY",
        )?;
        store.bucket = bucket;
        return store.get(&key).map_err(|e| anyhow!("{src}: {e}"));
    }
    std::fs::read(src).with_context(|| format!("reading {src}"))
}

impl Viewer {
    /// Opens `src`, paused at tick 0, following slot 0.
    pub fn open(src: &str) -> Result<Self> {
        let replay = Replay::from_bytes(&fetch(src)?).with_context(|| format!("decoding {src}"))?;
        Ok(Self {
            follow: (replay.header.player_count > 0).then_some(0),
            replay: Arc::new(replay),
            source: src.to_string(),
            playing: true,
            speed: 1.0,
            seek: None,
        })
    }

    /// The replay's scene, built with its seed and played back from tick 0.
    pub fn build(&self, r: &mut Renderer) -> Result<Demo> {
        let replay = self.replay.clone();
        let mut install = move |app: &mut fate_core::App| playback::install(app, replay.clone());
        let h = &self.replay.header;
        let mut demo = Demo::with_drive(r, &h.scenario, h.seed, Drive::Custom(&mut install))
            .map_err(anyhow::Error::msg)?;
        if demo.app.world.get_resource::<Playback>().is_none() {
            anyhow::bail!("scene {} cannot play a replay", h.scenario);
        }
        demo.paused = true;
        Ok(demo)
    }

    /// Before the frame: a seek, then this frame's ticks. Returns a rebuilt
    /// scene after a seek back, for the client to swap in.
    pub fn before_frame(
        &mut self,
        demo: &mut Demo,
        r: &mut Renderer,
        dt: f64,
    ) -> Result<Option<Demo>> {
        let mut rebuilt = None;
        if let Some(to) = self.seek.take() {
            let to = to.min(self.replay.ticks());
            let now = demo.app.tick().0;
            let d = if to < now {
                rebuilt.insert(self.build(r)?)
            } else {
                demo
            };
            d.paused = true;
            let now = d.app.tick().0;
            d.app.step_ticks(to - now);
            self.camera(d);
            return Ok(rebuilt);
        }
        // The demo stays paused: the viewer runs its frame at its speed.
        demo.paused = true;
        if demo.app.tick().0 >= self.replay.ticks() {
            self.playing = false;
        }
        let dt = if self.playing {
            dt * f64::from(self.speed)
        } else {
            0.0
        };
        demo.app.run_frame(dt);
        self.camera(demo);
        Ok(rebuilt)
    }

    /// Applies what the panel asked for.
    pub fn apply(&mut self, events: &[ReplayEvent], demo: &mut Demo) {
        for &e in events {
            match e {
                ReplayEvent::Play(p) => {
                    if p && demo.app.tick().0 >= self.replay.ticks() {
                        self.seek = Some(0);
                    }
                    self.playing = p;
                }
                ReplayEvent::Seek(t) => self.seek = Some(t),
                ReplayEvent::Speed(s) => self.speed = s,
                ReplayEvent::Follow(slot) => {
                    self.follow = slot;
                    if slot.is_none() {
                        demo.mode = CameraMode::Orbit;
                    }
                    self.camera(demo);
                }
            }
        }
    }

    /// Points the chase camera at the followed slot's vehicle.
    fn camera(&self, demo: &mut Demo) {
        let Some(slot) = self.follow else {
            return;
        };
        let w = &demo.app.world;
        let part = w.get_resource::<Vehicles>().and_then(|vs| {
            vs.0.iter()
                .find(|v| w.get::<DriverInput>(v.entity).is_some_and(|d| d.0 == slot))
                .and_then(|v| v.parts.first().copied())
        });
        if let Some(p) = part {
            demo.mode = CameraMode::Chase;
            demo.focus = Some(p);
        }
    }

    /// The panel's view of `demo` now.
    pub fn view(&self, demo: &Demo) -> ReplayView {
        let w = &demo.app.world;
        let tick = demo.app.tick().0;
        let h = &self.replay.header;
        let rate = u32::from(h.tick_rate.max(1));
        let log = self.replay.match_log.as_ref();
        let p = w.get_resource::<Playback>();
        let sessions: Vec<_> = log
            .map(|l| l.sessions.iter().filter(|s| s.tick < tick).collect())
            .unwrap_or_default();
        let wrecks = p.map(|p| p.wrecks.as_slice()).unwrap_or_default();
        let mut players = Vec::new();
        if let Some(vs) = w.get_resource::<Vehicles>() {
            let physics = w.get_resource::<Physics>();
            for v in &vs.0 {
                let Some(slot) = w.get::<DriverInput>(v.entity).map(|d| d.0) else {
                    continue;
                };
                let last = sessions.iter().rev().find(|s| usize::from(s.slot) == slot);
                let status = match (log.is_some_and(|l| !l.sessions.is_empty()), last) {
                    (false, _) => "in",
                    (true, None) => "not in yet",
                    (true, Some(s)) => match s.kind {
                        SessionKind::Join => "in",
                        SessionKind::Lost => "dropped",
                        SessionKind::Left => "left",
                    },
                };
                let account = sessions
                    .iter()
                    .rev()
                    .find(|s| usize::from(s.slot) == slot && s.kind == SessionKind::Join)
                    .map(|s| s.account);
                let (now, max) = v
                    .parts
                    .iter()
                    .filter_map(|&e| w.get::<PartHealth>(e))
                    .fold((0.0, 0.0), |(n, m), h| (n + h.current.max(0.0), m + h.max));
                let speed = physics.map_or(0.0, |ph| {
                    ph.world.body_state(v.assembly.root).lin_vel.length()
                });
                players.push(PlayerRow {
                    slot,
                    name: match account {
                        Some(a) => format!("Slot {slot} · account {a}"),
                        None => format!("Slot {slot}"),
                    },
                    team: w.get::<Team>(v.entity).map(|t| t.0),
                    status: status.into(),
                    health: if max > 0.0 { now / max } else { 1.0 },
                    speed_kmh: speed * 3.6,
                    wrecked: wrecks.iter().any(|x| x.victim == Some(slot)),
                });
            }
        }
        players.sort_by_key(|r| r.slot);
        let mut feed: Vec<(u32, String)> = sessions
            .iter()
            .map(|s| {
                let what = match s.kind {
                    SessionKind::Join => "joined",
                    SessionKind::Lost => "dropped",
                    SessionKind::Left => "left",
                };
                (
                    s.tick,
                    format!("{} slot {} {what}", clock(s.tick, rate), s.slot),
                )
            })
            .collect();
        for x in wrecks {
            let who = x
                .victim
                .map_or("a vehicle".to_string(), |s| format!("slot {s}"));
            let by = x.by.map_or(String::new(), |s| format!(" by slot {s}"));
            feed.push((x.tick, format!("{} {who} wrecked{by}", clock(x.tick, rate))));
        }
        feed.sort_by_key(|f| f.0);
        let total = log.map_or(0, |l| l.checkpoints.len());
        let (check, check_ok) = match p {
            _ if total == 0 => (
                "No checkpoints: not a match replay, nothing to check".into(),
                None,
            ),
            Some(Playback {
                mismatch: Some((t, stored, now)),
                ..
            }) => (
                format!("Diverged at tick {t}: stored {stored:016x}, now {now:016x}"),
                Some(false),
            ),
            Some(p) if p.checked > 0 => (
                format!("{} of {total} checkpoints match so far", p.checked),
                Some(true),
            ),
            _ => (format!("0 of {total} checkpoints checked"), None),
        };
        ReplayView {
            title: match log {
                Some(l) => format!("Match {} · {}", l.match_id, l.activity),
                None => format!("Replay · {}", h.scenario),
            },
            source: self.source.clone(),
            tick,
            ticks: self.replay.ticks(),
            tick_rate: rate,
            playing: self.playing,
            speed: self.speed,
            check,
            check_ok,
            players,
            following: self.follow,
            feed: feed.into_iter().map(|f| f.1).collect(),
        }
    }
}
