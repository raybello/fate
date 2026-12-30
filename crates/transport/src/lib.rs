//! Fate transport (FATE-55, spec 07b §2): moves fate-net datagrams and
//! reliable events between a client and an activity server.
//!
//! - [`Transport`]: what a game loop talks to, whatever the link.
//! - [`cert`]: certificate hashes as dev clients pin them.
//! - [`endpoint`]: a match's WebTransport and WebSocket URLs, from the
//!   store's `host:port` and the join flow's WSS template.
//! - [`frame`]: the control-stream and WebSocket framing.
//! - [`stats`]: RTT, loss and jitter for the HUD.
//! - [`sim`]: an in-process pair over `fate_net::sim_link`, for tests and
//!   the headless runner.
//! - [`native`] (not on wasm): the WebTransport server and client on
//!   wtransport, with the WebSocket fallback, and the dev server's loop.
//!
//! - [`ring`]: the shared-memory ring between the browser's network worker
//!   and the game.
//! - [`web`] (wasm only): the browser transport over that worker.

use fate_net::events::Event;

pub mod cert;
pub mod endpoint;
pub mod frame;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
pub mod ring;
pub mod sim;
pub mod stats;
#[cfg(target_arch = "wasm32")]
pub mod web;

pub use stats::{LinkStats, TransportKind};

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME, fate_net::CRATE_NAME];

/// Something that arrived.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// A fate-net datagram's bytes.
    Datagram(Vec<u8>),
    /// A reliable event, in order.
    Event(Event),
    /// The link closed, and why.
    Closed(String),
}

/// One end of a link, as a game loop sees it: sends never block, and
/// `poll` returns what has arrived since the last call.
pub trait Transport {
    /// Sends a datagram, unreliable and unordered. Never blocks: a datagram
    /// that cannot go is counted in [`LinkStats::datagrams_dropped`].
    fn send_datagram(&self, bytes: &[u8]);
    /// Sends a reliable event, in order.
    fn send_reliable(&self, e: &Event);
    /// Everything that has arrived.
    fn poll(&mut self) -> Vec<Incoming>;
    /// The link's numbers.
    fn stats(&self) -> LinkStats;
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, "fate-transport");
    }
}
