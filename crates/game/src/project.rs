//! Settlement project contributions through the store (FATE-52, FATE-136):
//! a mission's `Contribute` objective claims its reward with the scavenge
//! claims, contributes the project's needs, and completes when the store
//! reports the project done.
//!
//! The store owns the project (`data/settlements/projects.ron`): what was
//! contributed, and the utilities its completion unlocks on the account.
//! The sim only sends calls and reads the replies, by request id, through
//! the bridge ([`crate::meta_bridge`]).
//!
//! ```mermaid
//! stateDiagram-v2
//!   [*] --> Claim: objective starts (store mode on)
//!   Claim --> Claim: claim_items waits for the claim window
//!   Claim --> Contribute: Grant reply (the reward is in the store)
//!   Contribute --> Done: Progress reply, done
//!   Contribute --> Contribute: an error, retried after RETRY_TICKS
//!   Done --> [*]
//! ```
//!
//! With the store mode off (the headless scenes; the clients have it on
//! since FATE-136 part 3b), the objective completes at once and the
//! mission's `GrantUtility` stands in, as in Mission 2's first PR.
//!
//! The calls are kept in the save ([`ProjectCalls`]), and a resume resends
//! them unchanged, so the store replays its answers instead of granting or
//! taking twice.

use bevy_ecs::message::Messages;
use bevy_ecs::prelude::*;
use fate_meta::wire::{Call, Reply};
use fate_meta::{LootSourceId, MaterialId, ProjectId, ProjectProgress, RequestId, SoloRewardClaim};
use serde::{Deserialize, Serialize};

use crate::meta_bridge::{MetaReply, MetaRequests};

/// Ticks before a refused contribution is sent again.
pub const RETRY_TICKS: u32 = 300;

/// A `Contribute` objective's calls and the store's last answer. Saved
/// with the mission, so a restart resends the same calls.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectCalls {
    /// The reward claim sent, if any.
    pub claim: Option<SoloRewardClaim>,
    /// The claim was granted.
    pub granted: bool,
    /// The contribution sent: its request id and materials (grams).
    pub contribute: Option<(RequestId, Vec<(MaterialId, u32)>)>,
    /// The project's progress, from the last reply.
    pub progress: Option<ProjectProgress>,
    /// Not before this tick: the retry after a refused contribution.
    #[serde(default)]
    pub retry_at: u32,
    /// Calls to resend on resume (set by [`ProjectCalls::resumed`]).
    #[serde(skip)]
    pub resend: bool,
    /// The bridge request ids the claim's and the contribution's replies
    /// come back under: the calls' own ids at first, new ones when a
    /// resume resends them (the store still replays by the calls' ids).
    #[serde(skip)]
    pub awaiting: (Option<RequestId>, Option<RequestId>),
}

impl ProjectCalls {
    /// The calls as a resume should see them: sent calls go again.
    pub fn resumed(mut self) -> Self {
        self.resend = self.claim.is_some() || self.contribute.is_some();
        self
    }

    /// The project is done.
    pub fn done(&self) -> bool {
        self.progress.as_ref().is_some_and(|p| p.done)
    }
}

/// The materials a project still needs, grams, from the solo catalog.
fn needs(project: ProjectId) -> Vec<(MaterialId, u32)> {
    let (_, catalog, _) = crate::meta_bridge::solo_parts();
    catalog
        .projects
        .get(&project)
        .map(|d| d.needs.iter().map(|(m, g)| (*m, *g as u32)).collect())
        .unwrap_or_default()
}

/// One tick of a `Contribute` objective for `project` with the reward
/// `sources` (loot source keys, each claimed once). Returns whether the
/// objective is met.
pub fn step(
    world: &mut World,
    calls: &mut ProjectCalls,
    project: &str,
    sources: &[(String, u16)],
) -> bool {
    if !crate::inventory_store::active(world) {
        return true;
    }
    if calls.done() {
        return true;
    }
    let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
    let project = ProjectId::of(project);
    // A resume resends what was in flight, unchanged.
    if std::mem::take(&mut calls.resend) {
        if let Some(c) = calls.claim.clone().filter(|_| !calls.granted) {
            calls.awaiting.0 = Some(push(world, tick, Call::ClaimSoloRewards { claim: c }));
        }
        if let Some((req, mats)) = calls.contribute.clone() {
            calls.awaiting.1 = Some(push(world, tick, Call::Contribute { req, project, mats }));
        }
    }
    // The store's answers, matched by request id.
    let replies: Vec<MetaReply> = world
        .get_resource::<Messages<MetaReply>>()
        .map(|m| m.iter_current_update_messages().cloned().collect())
        .unwrap_or_default();
    for r in replies {
        if calls.awaiting.0 == Some(r.id) && !calls.granted {
            match r.result {
                Ok(Reply::Grant(_)) => calls.granted = true,
                // Refused whole (implausible, or over a cap): claim again.
                _ => calls.claim = None,
            }
        } else if calls.awaiting.1 == Some(r.id) {
            match r.result {
                Ok(Reply::Progress(p)) => calls.progress = Some(p),
                // Already complete (a replay after the store finished it).
                Err(fate_meta::MetaError::Conflict) => {
                    calls.progress = Some(ProjectProgress {
                        project,
                        materials_in: needs(project)
                            .into_iter()
                            .map(|(m, g)| (m, g as u64))
                            .collect(),
                        done: true,
                    })
                }
                _ => {
                    calls.contribute = None;
                    calls.retry_at = tick + RETRY_TICKS;
                }
            }
        }
    }
    if calls.done() {
        return true;
    }
    if calls.claim.is_none() {
        let items: Vec<(LootSourceId, u16)> = sources
            .iter()
            .map(|(s, n)| (LootSourceId::of(s), *n))
            .collect();
        if let Some((id, claim)) = crate::inventory_store::claim_items(world, &items) {
            calls.claim = Some(claim);
            calls.awaiting.0 = Some(id);
        }
    } else if calls.granted && calls.contribute.is_none() && tick >= calls.retry_at {
        let mats = needs(project);
        let id = world
            .resource_mut::<MetaRequests>()
            .push(tick, 0, |req| Call::Contribute {
                req,
                project,
                mats: mats.clone(),
            });
        calls.contribute = Some((id, mats));
        calls.awaiting.1 = Some(id);
    }
    false
}

fn push(world: &mut World, tick: u32, call: Call) -> RequestId {
    world.resource_mut::<MetaRequests>().push(tick, 0, |_| call)
}

/// The HUD's progress text: each material's units in over the units
/// needed, or what the objective waits for.
pub fn hud_line(calls: &ProjectCalls, project: &str) -> String {
    let (_, catalog, _) = crate::meta_bridge::solo_parts();
    let id = ProjectId::of(project);
    let Some(def) = catalog.projects.get(&id) else {
        return String::new();
    };
    let Some(p) = &calls.progress else {
        return if calls.granted {
            "contributing".into()
        } else {
            "waiting for the store".into()
        };
    };
    def.needs
        .iter()
        .map(|(m, need)| {
            let have = p.materials_in.iter().find(|x| x.0 == *m).map_or(0, |x| x.1);
            let unit = u64::from(catalog.unit_g(*m)).max(1);
            let name = catalog.materials.get(m).map_or_else(
                || "?".to_string(),
                |d| d.key.trim_start_matches("mat.").replace('_', " "),
            );
            format!("{name} {} / {}", have / unit, need / unit)
        })
        .collect::<Vec<_>>()
        .join(", ")
}
