//! The networked session: the server link, its overlay and the per-frame
//! exchange.

use super::*;

/// A networked match: the protocol glue and the link to the server.
pub struct NetSession {
    /// Prediction, interpolation and the overlay's numbers.
    pub play: fate_net::netplay::NetPlay,
    /// WebTransport or the WebSocket fallback.
    pub link: Box<dyn fate_transport::Transport>,
    /// Why the link closed, once it has.
    pub closed: Option<String>,
    pub(super) start_ms: f64,
}

impl NetSession {
    /// The server closed the link: the match is over, or the player was
    /// let go.
    pub fn is_closed(&self) -> bool {
        self.closed.is_some()
    }

    /// A session for a scene with `players` slots over `link`.
    pub fn new(players: usize, link: Box<dyn fate_transport::Transport>) -> Self {
        Self {
            play: fate_net::netplay::NetPlay::new(players, NET_HOLD),
            link,
            closed: None,
            start_ms: clock_ms(),
        }
    }

    /// The overlay lines, with the link's numbers.
    #[cfg(any(
        not(target_arch = "wasm32"),
        debug_assertions,
        feature = "net-diagnostics"
    ))]
    pub fn overlay(&self) -> String {
        let s = self.link.stats();
        let mut t = format!(
            "{}
link {:?} | {} KB in | loss {:.1} %",
            self.play.overlay().lines(),
            s.kind,
            s.bytes_in / 1000,
            s.loss * 100.0
        );
        if let Some(c) = &self.closed {
            t.push_str(&format!(
                "
closed: {c}"
            ));
        }
        t
    }
}

/// The input the activity server applies to every vehicle while the match
/// is not playing (`fate_server_activity::server::HOLD`).
pub const NET_HOLD: InputFrame = InputFrame {
    throttle: 0,
    brake: 255,
    steer: 0,
    buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
    aim_yaw: 0,
    aim_pitch: 0,
    aim_range: 0,
};

impl Demo {
    /// A networked frame (FATE-57 part 3): takes in what arrived, predicts
    /// the ticks due from the live input, sends the inputs, and runs the
    /// frame schedule on the newest state.
    pub(super) fn net_frame(&mut self, dt: f64) {
        let Some(net) = self.net.as_mut() else { return };
        let now_us = ((clock_ms() - net.start_ms) * 1000.0).max(0.0) as u64;
        for i in net.link.poll() {
            match i {
                fate_transport::Incoming::Datagram(d) => net.play.on_datagram(&d, now_us),
                fate_transport::Incoming::Event(e) => net.play.on_event(&mut self.app, &e),
                fate_transport::Incoming::Closed(why) => net.closed = Some(why),
            }
        }
        let live = self
            .app
            .world
            .get_resource::<LiveInput>()
            .map_or(NET_HOLD, |l| l.0);
        let before = self.app.tick().0;
        for d in net.play.frame(&mut self.app, now_us, dt as f32, live) {
            net.link.send_datagram(&d);
        }
        let ticks = self.app.tick().0.saturating_sub(before);
        // Brawl's cues show while the server's match runs, not by the clock
        // the scene keeps offline.
        if self
            .app
            .world
            .contains_resource::<fate_game::brawl::BrawlRun>()
        {
            let clock = net.play.match_clock(self.app.tick().0);
            self.app.world.insert_resource(clock);
        }
        // The cues are this player's, whatever slot the server gave them.
        let slot = net.play.own_entity().and_then(|e| {
            let d = self.app.world.get::<fate_game::vehicle::DriverInput>(e)?;
            Some(fate_game::activity::LocalSlot(d.0))
        });
        if let Some(slot) = slot {
            self.app.world.insert_resource(slot);
        }
        // The match's cues are the other vehicles (FATE-60).
        self.cues.own_vehicle = net.play.own_entity();
        if let Some(e) = net.play.own_entity()
            && let Some(v) = self
                .app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>()
                .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
        {
            self.focus = v.parts.first().copied();
        }
        *self.app.world.resource_mut::<fate_core::FrameTime>() = fate_core::FrameTime {
            frame_dt: dt,
            alpha: 1.0,
            ticks_this_frame: ticks,
        };
        self.app.frame.run(&mut self.app.world);
    }
}
