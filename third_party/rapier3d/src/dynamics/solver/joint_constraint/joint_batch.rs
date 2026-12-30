//! Fate patch 2: wide solving of the scalar (serial) joints, bit for bit equal to solving them
//! one at a time.
//!
//! The staged solver only builds SIMD joint chunks for colors of 64 joints or more, and its wide
//! rows come in another order than the scalar ones, so they give another result. This module
//! keeps the scalar builders and their rows as they are and only changes how the serial tail is
//! *solved*: joints that share no body are solved four at a time with the same operations in the
//! same row order.
//!
//! The schedule levels the serial joint list: a joint's level is one more than the highest level
//! already used by one of its bodies. Two joints of a level share no body, and two joints that
//! do share one keep their order, so every velocity goes through the same sequence of updates.

use crate::alloc_prelude::*;
use crate::dynamics::solver::SolverVel;
use crate::dynamics::solver::joint_constraint::joint_velocity_constraint::JointConstraint;
use crate::dynamics::solver::solver_body::SolverBodies;
use crate::math::{Real, SIMD_WIDTH, SimdReal, Vector};
use crate::utils::DotProduct;
use core::ops::Range;
use na::{SimdValue, Vector3};
use simba::simd::SimdPartialOrd;

/// Up to `SIMD_WIDTH` joints that share no body and have the same number of rows.
#[derive(Clone, Debug)]
pub(crate) struct JointBatch {
    /// First scalar row of each lane; an unused lane repeats lane 0.
    first_rows: [usize; SIMD_WIDTH],
    /// Solver bodies of each lane; `u32::MAX` (no body) for an unused lane.
    bodies1: [u32; SIMD_WIDTH],
    bodies2: [u32; SIMD_WIDTH],
    /// Inverse masses of the two bodies, shared across all rows of the batch.
    im1: Vector3<SimdReal>,
    im2: Vector3<SimdReal>,
    lanes: usize,
    num_rows: usize,
    /// First wide row, in [`JointBatches::rows`].
    first_wide_row: usize,
}

/// One constraint row of the joints of a batch, in the layout the solve reads it.
#[derive(Copy, Clone)]
struct WideRow {
    lin_jac: Vector3<SimdReal>,
    ang_jac1: Vector3<SimdReal>,
    ang_jac2: Vector3<SimdReal>,
    ii_ang_jac1: Vector3<SimdReal>,
    ii_ang_jac2: Vector3<SimdReal>,
    impulse: SimdReal,
    impulse_bounds: [SimdReal; 2],
    inv_lhs: SimdReal,
    rhs: SimdReal,
    rhs_wo_bias: SimdReal,
    cfm_gain: SimdReal,
}

/// The batches of every solve group and their wide rows.
#[derive(Default)]
pub(crate) struct JointBatches {
    batches: Vec<JointBatch>,
    rows: Vec<WideRow>,
    num_wide_rows: usize,
    // Workspaces of `push_group`.
    body_levels: Vec<u32>,
    order: Vec<(u32, usize, usize)>,
}

impl JointBatches {
    pub fn clear(&mut self) {
        self.batches.clear();
        self.rows.clear();
        self.num_wide_rows = 0;
    }

    /// Schedules the serial joints of one group. `joints` yields, in solving order, each
    /// joint's bodies and row range. Returns the group's range of batches.
    pub fn push_group(
        &mut self,
        joints: impl Iterator<Item = ([u32; 2], Range<usize>)> + Clone,
    ) -> Range<usize> {
        let start = self.batches.len();
        self.body_levels.clear();
        self.order.clear();
        for (i, (bodies, rows)) in joints.clone().enumerate() {
            if rows.is_empty() {
                continue;
            }
            let mut level = 0;
            for b in bodies.into_iter().filter(|b| *b != u32::MAX) {
                if self.body_levels.len() <= b as usize {
                    self.body_levels.resize(b as usize + 1, 0);
                }
                level = level.max(self.body_levels[b as usize]);
            }
            for b in bodies.into_iter().filter(|b| *b != u32::MAX) {
                self.body_levels[b as usize] = level + 1;
            }
            self.order.push((level, rows.len(), i));
        }
        self.order.sort_unstable();

        let joints: Vec<_> = joints.collect();
        for run in self.order.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            for lanes in run.chunks(SIMD_WIDTH) {
                let num_rows = lanes[0].1;
                let zero = SimdReal::splat(0.0);
                let mut batch = JointBatch {
                    first_rows: [joints[lanes[0].2].1.start; SIMD_WIDTH],
                    bodies1: [u32::MAX; SIMD_WIDTH],
                    bodies2: [u32::MAX; SIMD_WIDTH],
                    im1: Vector3::repeat(zero),
                    im2: Vector3::repeat(zero),
                    lanes: lanes.len(),
                    num_rows,
                    first_wide_row: self.num_wide_rows,
                };
                for (l, (_, _, i)) in lanes.iter().enumerate() {
                    let ([body1, body2], rows) = &joints[*i];
                    batch.first_rows[l] = rows.start;
                    batch.bodies1[l] = *body1;
                    batch.bodies2[l] = *body2;
                }
                self.num_wide_rows += num_rows;
                self.batches.push(batch);
            }
        }
        start..self.batches.len()
    }

    /// Allocates the wide rows of the scheduled batches.
    pub fn finish(&mut self) {
        let zero = SimdReal::splat(0.0);
        let row = WideRow {
            lin_jac: Vector3::repeat(zero),
            ang_jac1: Vector3::repeat(zero),
            ang_jac2: Vector3::repeat(zero),
            ii_ang_jac1: Vector3::repeat(zero),
            ii_ang_jac2: Vector3::repeat(zero),
            impulse: zero,
            impulse_bounds: [zero; 2],
            inv_lhs: zero,
            rhs: zero,
            rhs_wo_bias: zero,
            cfm_gain: zero,
        };
        self.rows.resize(self.num_wide_rows, row);
    }

    /// Solves the given batches once. `load` copies the scalar rows in first (the first pass
    /// after the rows were rebuilt), `store` copies the impulses back at the end (the last pass
    /// before anything reads them).
    #[allow(clippy::too_many_arguments)]
    pub fn solve(
        &mut self,
        batches: Range<usize>,
        scalar: &mut [JointConstraint<Real, 1>],
        bodies: &mut SolverBodies,
        wo_bias: bool,
        warmstart: bool,
        load: bool,
        store: bool,
    ) {
        match (wo_bias, warmstart) {
            (false, false) => {
                self.solve_inner::<false, false>(batches, scalar, bodies, load, store)
            }
            (false, true) => self.solve_inner::<false, true>(batches, scalar, bodies, load, store),
            (true, false) => self.solve_inner::<true, false>(batches, scalar, bodies, load, store),
            (true, true) => self.solve_inner::<true, true>(batches, scalar, bodies, load, store),
        }
    }

    fn solve_inner<const WO_BIAS: bool, const WARMSTART: bool>(
        &mut self,
        batches: Range<usize>,
        scalar: &mut [JointConstraint<Real, 1>],
        bodies: &mut SolverBodies,
        load: bool,
        store: bool,
    ) {
        for batch in &mut self.batches[batches] {
            let rows = &mut self.rows[batch.first_wide_row..][..batch.num_rows];
            if load {
                let c0 = batch.first_rows.map(|i| &scalar[i]);
                let vec = |f: fn(&JointConstraint<Real, 1>) -> Vector| {
                    let v = c0.map(f);
                    Vector3::new(
                        SimdReal::from(v.map(|v| v.x)),
                        SimdReal::from(v.map(|v| v.y)),
                        SimdReal::from(v.map(|v| v.z)),
                    )
                };
                batch.im1 = vec(|c| c.im1);
                batch.im2 = vec(|c| c.im2);
                for (k, row) in rows.iter_mut().enumerate() {
                    row.load(scalar, batch.first_rows.map(|first| first + k));
                }
            }
            let im1 = batch.im1;
            let im2 = batch.im2;
            let mut vel1 = bodies.gather_vels(batch.bodies1);
            let mut vel2 = bodies.gather_vels(batch.bodies2);
            for row in rows.iter_mut() {
                if WO_BIAS {
                    row.rhs = row.rhs_wo_bias;
                }
                if WARMSTART {
                    row.apply(row.impulse, &im1, &im2, &mut vel1, &mut vel2);
                }
                row.solve(&im1, &im2, &mut vel1, &mut vel2);
            }
            bodies.scatter_vels(batch.bodies1, vel1);
            bodies.scatter_vels(batch.bodies2, vel2);
            if store {
                for (k, row) in rows.iter().enumerate() {
                    for l in 0..batch.lanes {
                        scalar[batch.first_rows[l] + k].impulse = row.impulse.extract(l);
                    }
                }
            }
        }
    }
}

impl WideRow {
    #[inline]
    fn load(&mut self, scalar: &[JointConstraint<Real, 1>], ids: [usize; SIMD_WIDTH]) {
        let c = ids.map(|i| &scalar[i]);
        let real = |f: fn(&JointConstraint<Real, 1>) -> Real| SimdReal::from(c.map(f));
        let vector = |f: fn(&JointConstraint<Real, 1>) -> Vector| {
            let v = c.map(f);
            Vector3::new(
                SimdReal::from(v.map(|v| v.x)),
                SimdReal::from(v.map(|v| v.y)),
                SimdReal::from(v.map(|v| v.z)),
            )
        };
        *self = Self {
            lin_jac: vector(|c| c.lin_jac),
            ang_jac1: vector(|c| c.ang_jac1),
            ang_jac2: vector(|c| c.ang_jac2),
            ii_ang_jac1: vector(|c| c.ii_ang_jac1),
            ii_ang_jac2: vector(|c| c.ii_ang_jac2),
            impulse: real(|c| c.impulse),
            impulse_bounds: [real(|c| c.impulse_bounds[0]), real(|c| c.impulse_bounds[1])],
            inv_lhs: real(|c| c.inv_lhs),
            rhs: real(|c| c.rhs),
            rhs_wo_bias: real(|c| c.rhs_wo_bias),
            cfm_gain: real(|c| c.cfm_gain),
        };
    }

    /// The second half of `JointConstraint::solve_generic` (and all of `warmstart_generic`).
    #[inline(always)]
    fn apply(
        &self,
        impulse: SimdReal,
        im1: &Vector3<SimdReal>,
        im2: &Vector3<SimdReal>,
        vel1: &mut SolverVel<SimdReal>,
        vel2: &mut SolverVel<SimdReal>,
    ) {
        let lin_impulse = self.lin_jac * impulse;
        vel1.linear += lin_impulse.component_mul(im1);
        vel1.angular += self.ii_ang_jac1 * impulse;
        vel2.linear -= lin_impulse.component_mul(im2);
        vel2.angular -= self.ii_ang_jac2 * impulse;
    }

    /// `JointConstraint::solve_generic`, operation for operation.
    #[inline(always)]
    fn solve(
        &mut self,
        im1: &Vector3<SimdReal>,
        im2: &Vector3<SimdReal>,
        vel1: &mut SolverVel<SimdReal>,
        vel2: &mut SolverVel<SimdReal>,
    ) {
        let dlinvel = self.lin_jac.gdot(vel2.linear - vel1.linear);
        let dangvel = self.ang_jac2.gdot(vel2.angular) - self.ang_jac1.gdot(vel1.angular);
        let rhs = dlinvel + dangvel + self.rhs;
        let total = clamp_like_scalar(
            self.impulse + self.inv_lhs * (rhs - self.cfm_gain * self.impulse),
            self.impulse_bounds,
        );
        let delta = total - self.impulse;
        self.impulse = total;
        self.apply(delta, im1, im2, vel1, vel2);
    }
}

/// The scalar `simd_clamp`: `x < min ? min : x > max ? max : x`. The wide one goes through
/// min/max instructions, which may answer `-0.0`, `+0.0` and NaN otherwise, and not the same on
/// every CPU.
#[inline(always)]
fn clamp_like_scalar(x: SimdReal, [min, max]: [SimdReal; 2]) -> SimdReal {
    min.select(x.simd_lt(min), max.select(x.simd_gt(max), x))
}
