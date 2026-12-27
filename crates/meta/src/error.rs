//! The one error type every backend returns (07a §1).

use serde::{Deserialize, Serialize};

/// Why a call failed. A failed mutating call changes nothing.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum MetaError {
    /// Bad session, a forged or unregistered server signature, someone
    /// else's row, or a sandbox item where a real one is required.
    #[error("unauthorized")]
    Unauthorized,
    /// No such row, slot, column or option.
    #[error("not found")]
    NotFound,
    /// A version or sequence mismatch, a request id reused for a different
    /// call, or a state that forbids the call (a wrecked vehicle, say).
    #[error("conflict")]
    Conflict,
    /// A cap: the tuning cap, the Exotic equip limit, the garage size.
    #[error("cap exceeded")]
    CapExceeded,
    /// A solo claim that fails the plausibility checks (07a §6).
    #[error("implausible claim")]
    Implausible,
    /// Not enough materials for a craft, tune, repair or contribution.
    #[error("insufficient materials")]
    InsufficientMaterials,
    /// Not allowed yet: no pattern, a rarity the settlement cannot craft,
    /// an equipped item, the loaner.
    #[error("locked")]
    Locked,
    /// The backend failed (network, storage). Safe to retry with the same
    /// request id.
    #[error("backend: {0}")]
    Backend(String),
}
