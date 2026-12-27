//! The dupe-scan invariants (07a §6), shared by every backend's tests and
//! FATE-48's `fate-tools admin dupe-scan`.

use std::collections::{BTreeMap, BTreeSet};

use crate::*;

/// Checks the invariants and returns the first violation.
pub fn check_invariants(
    audit: &[AuditRow],
    items: impl IntoIterator<Item = ItemId>,
    stacks: impl IntoIterator<Item = ((AccountId, MaterialId), u64)>,
) -> Result<(), String> {
    match scan(audit, items, stacks).into_iter().next() {
        Some(v) => Err(v),
        None => Ok(()),
    }
}

/// The dupe scan (07a §6): every live item has exactly one creating row
/// (and destroyed items net to zero), every material stack equals the sum
/// of its deltas, and no `(request_id, seq)` repeats. Returns every
/// violation, sorted.
pub fn scan(
    audit: &[AuditRow],
    items: impl IntoIterator<Item = ItemId>,
    stacks: impl IntoIterator<Item = ((AccountId, MaterialId), u64)>,
) -> Vec<String> {
    let mut out = vec![];
    let mut created: BTreeMap<ItemId, i64> = BTreeMap::new();
    let mut sums: BTreeMap<(AccountId, MaterialId), i64> = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for r in audit {
        if !keys.insert((r.request_id, r.seq)) {
            out.push(format!("request {} seq {} repeats", r.request_id, r.seq));
        }
        match r.kind {
            AuditKind::ItemCreated | AuditKind::ItemDestroyed => {
                *created.entry(r.item.unwrap_or(0)).or_default() += r.delta;
            }
            AuditKind::Material => {
                *sums
                    .entry((r.owner, r.material.unwrap_or(MaterialId(0))))
                    .or_default() += r.delta;
            }
            _ => {}
        }
    }
    let live: BTreeSet<ItemId> = items.into_iter().collect();
    for id in &live {
        if created.get(id) != Some(&1) {
            out.push(format!(
                "item {id} has {:?} net creating rows",
                created.get(id)
            ));
        }
    }
    for (id, n) in &created {
        if *n != 0 && !live.contains(id) {
            out.push(format!("destroyed item {id} still counted {n}"));
        }
    }
    let stacks: BTreeMap<_, _> = stacks.into_iter().collect();
    for (k, amount) in &stacks {
        if sums.get(k).copied().unwrap_or(0) != *amount as i64 {
            out.push(format!(
                "stack {k:?} is {amount}, audit says {:?}",
                sums.get(k)
            ));
        }
    }
    for (k, sum) in &sums {
        if !stacks.contains_key(k) && *sum != 0 {
            out.push(format!("audit for {k:?} sums to {sum} with no stack"));
        }
    }
    out.sort();
    out
}
