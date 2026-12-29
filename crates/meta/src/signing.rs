//! What a trusted server signs for each trusted call. The store and the
//! servers both build the message here, so they cannot drift.

use crate::ids::*;
use crate::matchmaking::*;
use crate::rules::signing_bytes;
use crate::types::*;

/// `report_match_result`: the whole report. The match id makes it single
/// use.
pub fn report_match_result(report: &MatchResultReport) -> Vec<u8> {
    signing_bytes("fate.report_match_result", report)
}

/// `record_wreck`.
pub fn record_wreck(req: RequestId, vehicle: VehicleId, damage: &[(ItemId, u16)]) -> Vec<u8> {
    signing_bytes("fate.record_wreck", &(req, vehicle, damage))
}

/// `append_edits`.
pub fn append_edits(
    req: RequestId,
    world: WorldId,
    chunk: ChunkCoord,
    from_seq: u32,
    edits: &[EditRecord],
) -> Vec<u8> {
    signing_bytes("fate.append_edits", &(req, world, chunk, from_seq, edits))
}

/// `world`.
pub fn world(world: WorldId) -> Vec<u8> {
    signing_bytes("fate.world", &world)
}

/// `chunks`.
pub fn chunks(world: WorldId) -> Vec<u8> {
    signing_bytes("fate.chunks", &world)
}

/// `edits_since`.
pub fn edits_since(world: WorldId, chunk: ChunkCoord, seq: u32) -> Vec<u8> {
    signing_bytes("fate.edits_since", &(world, chunk, seq))
}

/// `put_snapshot`.
pub fn put_snapshot(
    req: RequestId,
    world: WorldId,
    chunk: ChunkCoord,
    upto_seq: u32,
    object_key: &str,
) -> Vec<u8> {
    signing_bytes(
        "fate.put_snapshot",
        &(req, world, chunk, upto_seq, object_key),
    )
}

/// `queue_depths`.
pub fn queue_depths() -> Vec<u8> {
    signing_bytes("fate.queue_depths", &())
}

/// `claim_match`.
pub fn claim_match(req: RequestId, activity: ActivityId, most: u32, teams: u8) -> Vec<u8> {
    signing_bytes("fate.claim_match", &(req, activity, most, teams))
}

/// `register_instance`: once per match, so the match id makes it single use.
pub fn register_instance(
    match_id: u64,
    server_id: u32,
    addr: &str,
    tokens: &[(AccountId, Vec<u8>)],
) -> Vec<u8> {
    signing_bytes(
        "fate.register_instance",
        &(match_id, server_id, addr, tokens),
    )
}

/// `open_matches`.
pub fn open_matches() -> Vec<u8> {
    signing_bytes("fate.open_matches", &())
}

/// `close_match`.
pub fn close_match(match_id: u64, requeue: bool) -> Vec<u8> {
    signing_bytes("fate.close_match", &(match_id, requeue))
}

/// A join token. The activity server checks this one, not the store.
pub fn join_token(token: &JoinToken) -> Vec<u8> {
    signing_bytes("fate.join_token", token)
}
