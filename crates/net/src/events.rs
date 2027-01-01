//! Reliable events (spec 07b §1): the messages that go on the control
//! stream, in order. The transport (FATE-55) frames each as a `u16` length
//! plus its bincode bytes; [`encode_event`] and [`decode_event`] are that
//! body.

use serde::{Deserialize, Serialize};

use crate::DecodeError;
use crate::entity::NetId;
use crate::messages::PROTOCOL_VERSION;

/// Why a server dropped a client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KickReason {
    /// The client speaks another protocol or wire table.
    VersionMismatch {
        /// The server's protocol version.
        server_protocol: u16,
        /// The server's build hash.
        server_build: u64,
    },
    /// The join token was bad, expired or for another match.
    BadToken,
    /// The match is full.
    Full,
    /// Anything else, for the log.
    Other(String),
}

/// A reliable event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// C2S, first on the control stream.
    Join {
        /// [`PROTOCOL_VERSION`] of the client.
        protocol_version: u16,
        /// [`build_hash`] of the client.
        build_hash: u64,
        /// The signed join token (07b §7).
        token: Vec<u8>,
    },
    /// S2C: you are in.
    JoinAccepted {
        /// Your player slot.
        player_id: u8,
        /// The vehicle you drive.
        own_net_id: NetId,
        /// The server's tick now.
        tick: u32,
        /// The world seed.
        world_seed: u64,
        /// The activity config id.
        activity_cfg: String,
    },
    /// An object appears: what to build for this id.
    Spawn {
        /// Its id.
        id: NetId,
        /// Its record class (`EntityKind` as a byte).
        kind: u8,
        /// The data id to build it from (vehicle, prefab or drone kind).
        def_id: String,
        /// The player slot that drives it.
        driver: Option<u8>,
        /// The chunk it is in.
        chunk: [i16; 3],
        /// Where in the chunk, m.
        local: [f32; 3],
        /// Its orientation, xyzw.
        rot: [f32; 4],
    },
    /// An object is gone for good.
    Despawn {
        /// Its id.
        id: NetId,
    },
    /// Your shot hit (shown as a hit marker).
    HitConfirm {
        /// The shooter.
        shooter: NetId,
        /// What was hit.
        target: NetId,
        /// The part index hit.
        part: u16,
        /// Damage dealt.
        damage: f32,
    },
    /// A part's health, the exact value.
    Damage {
        /// The vehicle.
        target: NetId,
        /// The part index.
        part: u16,
        /// Health, 0 to 1.
        health: f32,
    },
    /// A part came off.
    PartDetached {
        /// The vehicle.
        vehicle: NetId,
        /// The part index.
        part: u16,
        /// The loose part, if it is simulated on its own.
        debris: Option<NetId>,
    },
    /// A vehicle is wrecked.
    Wreck {
        /// The vehicle.
        vehicle: NetId,
    },
    /// A player's spark possessed something.
    Possess {
        /// The player slot.
        player: u8,
        /// What it possessed.
        target: NetId,
    },
    /// A player picked up an item.
    Pickup {
        /// The player slot.
        player: u8,
        /// The item instance.
        item: u64,
    },
    /// A chat line.
    Chat {
        /// The player slot.
        player: u8,
        /// The text.
        text: String,
    },
    /// A player's score.
    Score {
        /// The player slot.
        player: u8,
        /// Their score.
        score: i32,
    },
    /// The match is over.
    MatchEnd {
        /// The winning team, if any.
        winner_team: Option<u8>,
    },
    /// You are dropped.
    Kick {
        /// Why.
        reason: KickReason,
    },
    /// A terrain edit, in server order. The body is the world crate's edit
    /// encoding.
    TerrainEdit {
        /// Server order.
        seq: u32,
        /// The encoded edit.
        edit: Vec<u8>,
    },
    /// S2C: when the match plays. Before `playing_from` and from
    /// `playing_until` the server holds every vehicle still, so a predicting
    /// client does the same (FATE-57).
    MatchPhase {
        /// The first tick players control their vehicles.
        playing_from: u32,
        /// The first tick they no longer do, once known.
        playing_until: Option<u32>,
    },
    /// S2C: one piece of the world as it is, for a player who joined after
    /// the match started (FATE-57). The pieces, in order, make one capture.
    WorldState {
        /// The tick it was taken at.
        tick: u32,
        /// Which piece.
        part: u16,
        /// How many.
        parts: u16,
        /// The piece's bytes.
        bytes: Vec<u8>,
    },
    /// S2C: what the activity's HUD shows (FATE-63), when it changes and
    /// to a client that starts again from a full snapshot. Protocol 4.
    ActivityState(Box<crate::activity::ActivityState>),
    /// S2C: a player drives their own vehicle (FATE-60). Each client puts it
    /// in place of the vehicle its scene gave the slot
    /// (`fate_game::match_vehicle`). They come in the server's order and
    /// before anything else about that vehicle, `JoinAccepted` included.
    Loadout {
        /// The player slot.
        slot: u8,
        /// The vehicle, its parts and its weapons
        /// (`fate_game::match_vehicle::encode`).
        loadout: Vec<u8>,
    },
    /// S2C: a line for this player to read, such as why their own vehicle is
    /// not in the match.
    Notice {
        /// The text.
        text: String,
    },
}

fn bincode_cfg() -> impl bincode::config::Config {
    bincode::config::standard()
        .with_little_endian()
        .with_limit::<{ 64 * 1024 }>()
}

/// An event's bytes on the control stream (without the length prefix).
pub fn encode_event(e: &Event) -> Vec<u8> {
    bincode::serde::encode_to_vec(e, bincode_cfg()).expect("events serialise")
}

/// Reads an event's bytes.
pub fn decode_event(b: &[u8]) -> Result<Event, DecodeError> {
    let (e, n): (Event, usize) = bincode::serde::decode_from_slice(b, bincode_cfg())
        .map_err(|_| DecodeError::Invalid("event"))?;
    if n != b.len() {
        return Err(DecodeError::Invalid("trailing bytes after event"));
    }
    Ok(e)
}

/// The build hash a client sends in Join: the protocol version and the wire
/// tables in `data/net.ron`. Two builds interoperate exactly when it matches.
pub fn build_hash(cfg: &crate::NetConfig) -> u64 {
    cfg.wire_hash() ^ (u64::from(PROTOCOL_VERSION) << 48)
}

/// The server's check of a Join: `Ok` to accept, or the Kick to send.
pub fn check_join(join: &Event, cfg: &crate::NetConfig) -> Result<(), Event> {
    let ours = build_hash(cfg);
    match join {
        Event::Join {
            protocol_version,
            build_hash,
            ..
        } if *protocol_version == PROTOCOL_VERSION && *build_hash == ours => Ok(()),
        _ => Err(Event::Kick {
            reason: KickReason::VersionMismatch {
                server_protocol: PROTOCOL_VERSION,
                server_build: ours,
            },
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetConfig;

    #[test]
    fn a_join_from_another_build_is_kicked() {
        let cfg = NetConfig::builtin();
        let ok = Event::Join {
            protocol_version: PROTOCOL_VERSION,
            build_hash: build_hash(&cfg),
            token: vec![1, 2, 3],
        };
        assert_eq!(check_join(&ok, &cfg), Ok(()));
        let old = Event::Join {
            protocol_version: PROTOCOL_VERSION - 1,
            build_hash: build_hash(&cfg),
            token: vec![],
        };
        assert!(matches!(
            check_join(&old, &cfg),
            Err(Event::Kick {
                reason: KickReason::VersionMismatch { .. }
            })
        ));
        let mut other = cfg.clone();
        other.wheel.spin_bits = 6;
        let mismatch = Event::Join {
            protocol_version: PROTOCOL_VERSION,
            build_hash: build_hash(&other),
            token: vec![],
        };
        assert!(check_join(&mismatch, &cfg).is_err());
    }

    #[test]
    fn events_round_trip_and_garbage_is_refused() {
        let e = Event::Chat {
            player: 3,
            text: "gg".into(),
        };
        assert_eq!(decode_event(&encode_event(&e)).unwrap(), e);
        assert!(decode_event(&[0xFF, 0xFF, 0xFF]).is_err());
        let mut b = encode_event(&e);
        b.push(0);
        assert!(decode_event(&b).is_err());
    }

    #[test]
    fn older_protocols_are_kicked() {
        let cfg = NetConfig::builtin();
        for old in 1..PROTOCOL_VERSION {
            let join = Event::Join {
                protocol_version: old,
                build_hash: cfg.wire_hash() ^ (u64::from(old) << 48),
                token: vec![],
            };
            assert!(check_join(&join, &cfg).is_err(), "protocol {old}");
        }
        assert_eq!(PROTOCOL_VERSION, 6);
    }

    #[test]
    fn version_4_appends_its_event_and_older_events_keep_their_bytes() {
        // The variant index is the first byte: appending a variant moves no
        // older event.
        let chat = Event::Chat {
            player: 3,
            text: "gg".into(),
        };
        assert_eq!(encode_event(&chat), [10, 3, 2, b'g', b'g']);
        let phase = Event::MatchPhase {
            playing_from: 5,
            playing_until: None,
        };
        assert_eq!(encode_event(&phase), [15, 5, 0]);
        let wreck = Event::Wreck { vehicle: NetId(7) };
        assert_eq!(encode_event(&wreck), [7, 7]);
        let state = Event::ActivityState(Box::default());
        let b = encode_event(&state);
        assert_eq!(b[0], 17);
        assert_eq!(decode_event(&b).unwrap(), state);
    }

    #[test]
    fn version_5_appends_its_events_after_activity_state() {
        let state = Event::ActivityState(Box::default());
        assert_eq!(encode_event(&state)[0], 17);
        let loadout = Event::Loadout {
            slot: 2,
            loadout: vec![9],
        };
        assert_eq!(encode_event(&loadout), [18, 2, 1, 9]);
        let notice = Event::Notice { text: "no".into() };
        assert_eq!(encode_event(&notice), [19, 2, b'n', b'o']);
        assert_eq!(decode_event(&encode_event(&loadout)).unwrap(), loadout);
        assert_eq!(decode_event(&encode_event(&notice)).unwrap(), notice);
    }

    #[test]
    fn a_twelve_player_record_is_small() {
        use crate::activity::*;
        let s = ActivityState {
            activity: "scrapyard_brawl".into(),
            phase: ActivityPhase::Running,
            phase_until: Some(36_000),
            teams: vec![
                TeamScore { team: 0, score: 14 },
                TeamScore { team: 1, score: 11 },
            ],
            players: (0..12)
                .map(|i| PlayerLine {
                    slot: i,
                    team: Some(i % 2),
                    role: Some("guard".into()),
                    contribution: 40 + i32::from(i),
                    kills: 3,
                    deaths: 2,
                    connected: true,
                })
                .collect(),
            quota: Some(Quota {
                done: 2400,
                target: 6000,
            }),
            wave: Some(WaveClock {
                started: 2,
                next_at: Some(20_000),
                warn_from: Some(19_400),
                alive: 18,
            }),
            feed: (0..FEED_LINES as u32)
                .map(|i| FeedLine {
                    tick: 10_000 + i * 60,
                    by: Some(1),
                    victim: 2,
                })
                .collect(),
            fields: vec![ActivityField {
                key: "piles".into(),
                value: 3,
            }],
            winner_team: None,
            outcome: None,
        };
        let e = Event::ActivityState(Box::new(s));
        let b = encode_event(&e);
        assert_eq!(decode_event(&b).unwrap(), e);
        assert!(b.len() <= 320, "{} B", b.len());
    }
}
