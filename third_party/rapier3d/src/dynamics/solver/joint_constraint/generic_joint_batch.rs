//! Fate patch 3: wide solving of `GenericJointConstraint`s (multibody internal
//! and external joints), bit for bit equal to solving them one at a time.
//!
//! Consecutive constraints that act on the same pair of bodies/multibodies are
//! grouped into a block so their velocities are gathered and scattered once per
//! joint instead of once per row. Blocks are then level-scheduled so that two
//! blocks at the same level share neither a rigid body nor a multibody, and
//! blocks within a level that have the same DOF shape and row count are solved
//! `SIMD_WIDTH` at a time with the exact same arithmetic order as
//! `GenericJointConstraint::solve`.

use crate::alloc_prelude::*;
use crate::dynamics::solver::joint_constraint::generic_joint_constraint::GenericJointConstraint;
use crate::dynamics::solver::solver_body::SolverBodies;
use crate::math::{DVector, Real, SIMD_WIDTH, SimdReal};
use core::ops::Range;
use na::SimdValue;
use simba::simd::SimdPartialOrd;

/// One contiguous run of `GenericJointConstraint`s sharing the same pair of
/// bodies/multibodies (typically the rows of one joint).
#[derive(Clone, Debug)]
struct Block {
    first: usize,
    num_rows: usize,
    is_rb1: bool,
    sv1: u32,
    ndofs1: usize,
    is_rb2: bool,
    sv2: u32,
    ndofs2: usize,
}

/// Up to `SIMD_WIDTH` body-disjoint blocks with identical `(is_rb1, ndofs1,
/// is_rb2, ndofs2, num_rows)`.
#[derive(Clone, Debug)]
struct GenericBatch {
    /// First scalar constraint index of each lane; unused lanes repeat lane 0.
    first_rows: [usize; SIMD_WIDTH],
    sv1: [u32; SIMD_WIDTH],
    sv2: [u32; SIMD_WIDTH],
    is_rb1: bool,
    is_rb2: bool,
    ndofs1: usize,
    ndofs2: usize,
    lanes: usize,
    num_rows: usize,
    first_wide_row: usize,
}

/// Scalar fields of one wide row; its transposed jacobian slices live
/// contiguously in `GenericJointBatches::wide_jacs` starting at `jac_offset`:
/// `[j1: ndofs1, wj1: ndofs1, j2: ndofs2, wj2: ndofs2]`.
#[derive(Copy, Clone)]
struct WideGenericRow {
    impulse: SimdReal,
    impulse_bounds: [SimdReal; 2],
    inv_lhs: SimdReal,
    rhs: SimdReal,
    rhs_wo_bias: SimdReal,
    cfm_gain: SimdReal,
    jac_offset: usize,
}

/// Batched solver state for `GenericJointConstraint`s, reused across steps and
/// solve groups.
#[derive(Default)]
pub(crate) struct GenericJointBatches {
    batches: Vec<GenericBatch>,
    wide_rows: Vec<WideGenericRow>,
    wide_jacs: Vec<SimdReal>,
    // Workspaces reused across rebuilds and solves.
    blocks: Vec<Block>,
    body_levels: Vec<u32>,
    order: Vec<(u32, bool, usize, bool, usize, usize, usize)>,
    vel1_buf: Vec<SimdReal>,
    vel2_buf: Vec<SimdReal>,
}

impl GenericJointBatches {
    /// Builds the level-scheduled wide batches for the constraints of
    /// `group_index` (filtered by `in_group`).
    pub fn build(
        &mut self,
        constraints: &[GenericJointConstraint],
        in_group: impl Fn(usize) -> bool,
    ) {
        self.batches.clear();
        self.wide_rows.clear();
        self.wide_jacs.clear();
        self.blocks.clear();
        self.body_levels.clear();
        self.order.clear();

        // 1. Group consecutive in-group constraints that share the same
        //    (is_rb1, sv1, ndofs1, is_rb2, sv2, ndofs2) into one block.
        let mut k = 0;
        while k < constraints.len() {
            if !in_group(k) {
                k += 1;
                continue;
            }
            let c = &constraints[k];
            let first = k;
            k += 1;
            while k < constraints.len() && in_group(k) {
                let n = &constraints[k];
                if n.is_rigid_body1 == c.is_rigid_body1
                    && n.solver_vel1 == c.solver_vel1
                    && n.ndofs1 == c.ndofs1
                    && n.is_rigid_body2 == c.is_rigid_body2
                    && n.solver_vel2 == c.solver_vel2
                    && n.ndofs2 == c.ndofs2
                {
                    k += 1;
                } else {
                    break;
                }
            }
            self.blocks.push(Block {
                first,
                num_rows: k - first,
                is_rb1: c.is_rigid_body1,
                sv1: c.solver_vel1,
                ndofs1: c.ndofs1,
                is_rb2: c.is_rigid_body2,
                sv2: c.solver_vel2,
                ndofs2: c.ndofs2,
            });
        }

        if self.blocks.is_empty() {
            return;
        }

        // 2. Assign each block a level so same-level blocks touch disjoint
        //    rigid bodies and multibodies, while blocks sharing a body/multibody
        //    keep their exact original order.
        for (bi, b) in self.blocks.iter().enumerate() {
            let k1 = body_key(b.is_rb1, b.sv1, b.ndofs1);
            let k2 = body_key(b.is_rb2, b.sv2, b.ndofs2);
            let mut level = 0u32;
            for key in [k1, k2].into_iter().flatten() {
                if self.body_levels.len() <= key {
                    self.body_levels.resize(key + 1, 0);
                }
                level = level.max(self.body_levels[key]);
            }
            for key in [k1, k2].into_iter().flatten() {
                self.body_levels[key] = level + 1;
            }
            self.order.push((
                level,
                b.is_rb1,
                b.ndofs1,
                b.is_rb2,
                b.ndofs2,
                b.num_rows,
                bi,
            ));
        }
        self.order.sort_unstable();

        // 3. Chunk runs of identical (level, shape, num_rows) into SIMD_WIDTH lanes.
        let mut total_rows = 0usize;
        let mut total_jacs = 0usize;
        for run in self
            .order
            .chunk_by(|a, b| (a.0, a.1, a.2, a.3, a.4, a.5) == (b.0, b.1, b.2, b.3, b.4, b.5))
        {
            for chunk in run.chunks(SIMD_WIDTH) {
                let first_block = &self.blocks[chunk[0].6];
                let mut batch = GenericBatch {
                    first_rows: [first_block.first; SIMD_WIDTH],
                    sv1: [u32::MAX; SIMD_WIDTH],
                    sv2: [u32::MAX; SIMD_WIDTH],
                    is_rb1: first_block.is_rb1,
                    is_rb2: first_block.is_rb2,
                    ndofs1: first_block.ndofs1,
                    ndofs2: first_block.ndofs2,
                    lanes: chunk.len(),
                    num_rows: first_block.num_rows,
                    first_wide_row: total_rows,
                };
                for (l, item) in chunk.iter().enumerate() {
                    let blk = &self.blocks[item.6];
                    batch.first_rows[l] = blk.first;
                    batch.sv1[l] = blk.sv1;
                    batch.sv2[l] = blk.sv2;
                }
                let row_jac_len = 2 * (batch.ndofs1 + batch.ndofs2);
                if batch.lanes >= 2 {
                    total_rows += batch.num_rows;
                    total_jacs += batch.num_rows * row_jac_len;
                }
                self.batches.push(batch);
            }
        }

        let zero = SimdReal::splat(0.0);
        self.wide_rows.resize(
            total_rows,
            WideGenericRow {
                impulse: zero,
                impulse_bounds: [zero; 2],
                inv_lhs: zero,
                rhs: zero,
                rhs_wo_bias: zero,
                cfm_gain: zero,
                jac_offset: 0,
            },
        );
        self.wide_jacs.resize(total_jacs, zero);
        // Assign jac_offset for each wide row.
        let mut jac_cursor = 0usize;
        for batch in &self.batches {
            if batch.lanes < 2 {
                continue;
            }
            let row_jac_len = 2 * (batch.ndofs1 + batch.ndofs2);
            for k in 0..batch.num_rows {
                self.wide_rows[batch.first_wide_row + k].jac_offset = jac_cursor;
                jac_cursor += row_jac_len;
            }
        }
    }

    /// Solves the scheduled batches once.
    #[allow(clippy::too_many_arguments)]
    pub fn solve(
        &mut self,
        constraints: &mut [GenericJointConstraint],
        jacobians: &DVector,
        solver_bodies: &mut SolverBodies,
        generic_solver_vels: &mut DVector,
        wo_bias: bool,
        load: bool,
        store: bool,
    ) {
        if wo_bias {
            self.solve_inner::<true>(
                constraints,
                jacobians,
                solver_bodies,
                generic_solver_vels,
                load,
                store,
            );
        } else {
            self.solve_inner::<false>(
                constraints,
                jacobians,
                solver_bodies,
                generic_solver_vels,
                load,
                store,
            );
        }
    }

    fn solve_inner<const WO_BIAS: bool>(
        &mut self,
        constraints: &mut [GenericJointConstraint],
        jacobians: &DVector,
        solver_bodies: &mut SolverBodies,
        generic_solver_vels: &mut DVector,
        load: bool,
        store: bool,
    ) {
        let jac_slice = jacobians.as_slice();
        let zero = SimdReal::splat(0.0);

        for batch in &self.batches {
            if batch.lanes == 1 {
                let range: Range<usize> = batch.first_rows[0]..batch.first_rows[0] + batch.num_rows;
                for c in &mut constraints[range] {
                    if WO_BIAS {
                        c.remove_bias_from_rhs();
                    }
                    c.solve(jacobians, solver_bodies, generic_solver_vels);
                }
                continue;
            }

            let ndofs1 = batch.ndofs1;
            let ndofs2 = batch.ndofs2;
            let rows = &mut self.wide_rows[batch.first_wide_row..][..batch.num_rows];

            if load {
                for (k, row) in rows.iter_mut().enumerate() {
                    let ids = batch.first_rows.map(|first| first + k);
                    let cs = ids.map(|id| &constraints[id]);
                    row.impulse = SimdReal::from(cs.map(|c| c.impulse));
                    row.impulse_bounds = [
                        SimdReal::from(cs.map(|c| c.impulse_bounds[0])),
                        SimdReal::from(cs.map(|c| c.impulse_bounds[1])),
                    ];
                    row.inv_lhs = SimdReal::from(cs.map(|c| c.inv_lhs));
                    row.rhs = SimdReal::from(cs.map(|c| c.rhs));
                    row.rhs_wo_bias = SimdReal::from(cs.map(|c| c.rhs_wo_bias));
                    row.cfm_gain = SimdReal::from(cs.map(|c| c.cfm_gain));

                    let mut off = row.jac_offset;
                    let j1_ids = cs.map(|c| c.j_id1);
                    for d in 0..ndofs1 {
                        self.wide_jacs[off + d] =
                            SimdReal::from(j1_ids.map(|base| jac_slice[base + d]));
                    }
                    off += ndofs1;
                    for d in 0..ndofs1 {
                        self.wide_jacs[off + d] =
                            SimdReal::from(j1_ids.map(|base| jac_slice[base + ndofs1 + d]));
                    }
                    off += ndofs1;
                    let j2_ids = cs.map(|c| c.j_id2);
                    for d in 0..ndofs2 {
                        self.wide_jacs[off + d] =
                            SimdReal::from(j2_ids.map(|base| jac_slice[base + d]));
                    }
                    off += ndofs2;
                    for d in 0..ndofs2 {
                        self.wide_jacs[off + d] =
                            SimdReal::from(j2_ids.map(|base| jac_slice[base + ndofs2 + d]));
                    }
                }
            }

            if self.vel1_buf.len() < ndofs1 {
                self.vel1_buf.resize(ndofs1, zero);
            }
            if self.vel2_buf.len() < ndofs2 {
                self.vel2_buf.resize(ndofs2, zero);
            }
            let v1 = &mut self.vel1_buf[..ndofs1];
            let v2 = &mut self.vel2_buf[..ndofs2];

            if ndofs1 > 0 {
                gather_side(
                    batch.is_rb1,
                    batch.sv1,
                    ndofs1,
                    solver_bodies,
                    generic_solver_vels.as_slice(),
                    v1,
                );
            }
            if ndofs2 > 0 {
                gather_side(
                    batch.is_rb2,
                    batch.sv2,
                    ndofs2,
                    solver_bodies,
                    generic_solver_vels.as_slice(),
                    v2,
                );
            }

            for row in rows.iter_mut() {
                if WO_BIAS {
                    row.rhs = row.rhs_wo_bias;
                }
                let base = row.jac_offset;
                let j1 = &self.wide_jacs[base..base + ndofs1];
                let wj1 = &self.wide_jacs[base + ndofs1..base + 2 * ndofs1];
                let j2_off = base + 2 * ndofs1;
                let j2 = &self.wide_jacs[j2_off..j2_off + ndofs2];
                let wj2 = &self.wide_jacs[j2_off + ndofs2..j2_off + 2 * ndofs2];

                let vel1 = if ndofs1 > 0 { dot_wide(j1, v1) } else { zero };
                let vel2 = if ndofs2 > 0 { dot_wide(j2, v2) } else { zero };

                let dvel = row.rhs + (vel2 - vel1);
                let total = clamp_like_scalar(
                    row.impulse + row.inv_lhs * (dvel - row.cfm_gain * row.impulse),
                    row.impulse_bounds,
                );
                let delta = total - row.impulse;
                row.impulse = total;

                for d in 0..ndofs1 {
                    v1[d] = delta * wj1[d] + v1[d];
                }
                let neg_delta = -delta;
                for d in 0..ndofs2 {
                    v2[d] = neg_delta * wj2[d] + v2[d];
                }
            }

            if ndofs1 > 0 {
                scatter_side(
                    batch.is_rb1,
                    batch.sv1,
                    batch.lanes,
                    ndofs1,
                    solver_bodies,
                    generic_solver_vels.as_mut_slice(),
                    v1,
                );
            }
            if ndofs2 > 0 {
                scatter_side(
                    batch.is_rb2,
                    batch.sv2,
                    batch.lanes,
                    ndofs2,
                    solver_bodies,
                    generic_solver_vels.as_mut_slice(),
                    v2,
                );
            }

            if store {
                for (k, row) in rows.iter().enumerate() {
                    for l in 0..batch.lanes {
                        constraints[batch.first_rows[l] + k].impulse = row.impulse.extract(l);
                    }
                }
            }
        }
    }
}

#[inline]
fn body_key(is_rb: bool, sv: u32, ndofs: usize) -> Option<usize> {
    if sv == u32::MAX || ndofs == 0 {
        None
    } else if is_rb {
        Some((sv as usize) * 2)
    } else {
        Some((sv as usize) * 2 + 1)
    }
}

/// Exact SIMD equivalent of `nalgebra::Matrix::dot` (8-way unrolled for
/// length >= 8, scalar tail for the remainder).
#[inline(always)]
fn dot_wide(a: &[SimdReal], b: &[SimdReal]) -> SimdReal {
    let n = a.len();
    let zero = SimdReal::splat(0.0);
    let mut res = zero;
    let mut acc0 = zero;
    let mut acc1 = zero;
    let mut acc2 = zero;
    let mut acc3 = zero;
    let mut acc4 = zero;
    let mut acc5 = zero;
    let mut acc6 = zero;
    let mut acc7 = zero;
    let mut i = 0;
    while n - i >= 8 {
        acc0 += a[i] * b[i];
        acc1 += a[i + 1] * b[i + 1];
        acc2 += a[i + 2] * b[i + 2];
        acc3 += a[i + 3] * b[i + 3];
        acc4 += a[i + 4] * b[i + 4];
        acc5 += a[i + 5] * b[i + 5];
        acc6 += a[i + 6] * b[i + 6];
        acc7 += a[i + 7] * b[i + 7];
        i += 8;
    }
    res += acc0 + acc4;
    res += acc1 + acc5;
    res += acc2 + acc6;
    res += acc3 + acc7;
    for k in i..n {
        res += a[k] * b[k];
    }
    res
}

#[inline(always)]
fn gather_side(
    is_rb: bool,
    svs: [u32; SIMD_WIDTH],
    ndofs: usize,
    solver_bodies: &SolverBodies,
    generic_vels: &[Real],
    out: &mut [SimdReal],
) {
    let all_valid = svs[0] != u32::MAX
        && svs[1] != u32::MAX
        && svs[2] != u32::MAX
        && svs[3] != u32::MAX;
    if is_rb {
        if all_valid {
            let s0 = solver_bodies.vels[svs[0] as usize].as_slice();
            let s1 = solver_bodies.vels[svs[1] as usize].as_slice();
            let s2 = solver_bodies.vels[svs[2] as usize].as_slice();
            let s3 = solver_bodies.vels[svs[3] as usize].as_slice();
            for d in 0..ndofs {
                out[d] = SimdReal::from([s0[d], s1[d], s2[d], s3[d]]);
            }
        } else {
            let slices = svs.map(|sv| {
                if sv == u32::MAX {
                    None
                } else {
                    Some(solver_bodies.vels[sv as usize].as_slice())
                }
            });
            for d in 0..ndofs {
                out[d] = SimdReal::from(slices.map(|s| s.map_or(0.0, |s| s[d])));
            }
        }
    } else if all_valid {
        let s0 = &generic_vels[svs[0] as usize..svs[0] as usize + ndofs];
        let s1 = &generic_vels[svs[1] as usize..svs[1] as usize + ndofs];
        let s2 = &generic_vels[svs[2] as usize..svs[2] as usize + ndofs];
        let s3 = &generic_vels[svs[3] as usize..svs[3] as usize + ndofs];
        for d in 0..ndofs {
            out[d] = SimdReal::from([s0[d], s1[d], s2[d], s3[d]]);
        }
    } else {
        for d in 0..ndofs {
            out[d] = SimdReal::from(svs.map(|sv| {
                if sv == u32::MAX {
                    0.0
                } else {
                    generic_vels[sv as usize + d]
                }
            }));
        }
    }
}

#[inline(always)]
fn scatter_side(
    is_rb: bool,
    svs: [u32; SIMD_WIDTH],
    lanes: usize,
    ndofs: usize,
    solver_bodies: &mut SolverBodies,
    generic_vels: &mut [Real],
    vals: &[SimdReal],
) {
    if is_rb {
        for l in 0..lanes {
            let sv = svs[l];
            if sv == u32::MAX {
                continue;
            }
            let dst = solver_bodies.vels[sv as usize].as_mut_slice();
            for d in 0..ndofs {
                dst[d] = vals[d].extract(l);
            }
        }
    } else {
        for l in 0..lanes {
            let sv = svs[l];
            if sv == u32::MAX {
                continue;
            }
            let dst = &mut generic_vels[sv as usize..sv as usize + ndofs];
            for d in 0..ndofs {
                dst[d] = vals[d].extract(l);
            }
        }
    }
}

#[inline(always)]
fn clamp_like_scalar(x: SimdReal, [min, max]: [SimdReal; 2]) -> SimdReal {
    min.select(x.simd_lt(min), max.select(x.simd_gt(max), x))
}
