//! What a trusted server signs for each trusted call. The store and the
//! servers both build the message here, so they cannot drift.

use crate::ids::*;
use crate::rules::signing_bytes;
use crate::types::*;

/// `grant_loot`: the whole report. The match id makes it single use.
pub fn grant_loot(report: &MatchResultReport) -> Vec<u8> {
    signing_bytes("fate.grant_loot", report)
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
