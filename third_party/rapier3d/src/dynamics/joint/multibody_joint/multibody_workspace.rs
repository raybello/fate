use crate::alloc_prelude::*;
use crate::dynamics::RigidBodyVelocity;
use crate::math::{DVector, Real};

/// A temporary workspace for various updates of the multibody.
#[cfg_attr(feature = "serde-serialize", derive(Serialize, Deserialize))]
#[derive(Clone, Debug)]
pub(crate) struct MultibodyWorkspace {
    pub accs: Vec<RigidBodyVelocity<Real>>,
    pub ndofs_vec: DVector,
    /// Sorted ancestor-plus-self DoF column indices for each link.
    /// Every column outside this list is identically zero in that link's
    /// body jacobian and Coriolis matrices.
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub link_active_dofs: Vec<Vec<usize>>,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub link_active_dofs_ndofs: usize,
    /// Scratch buffers for `update_acceleration` and `free_velocity_energy_guard`.
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub pos_forces: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub gen_forces: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_v: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_f: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_f_pos: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_a: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_ma: DVector,
    #[cfg_attr(feature = "serde-serialize", serde(skip))]
    pub guard_mv: DVector,
}

impl MultibodyWorkspace {
    /// Create an empty workspace.
    pub fn new() -> Self {
        MultibodyWorkspace {
            accs: Vec::new(),
            ndofs_vec: DVector::zeros(0),
            link_active_dofs: Vec::new(),
            link_active_dofs_ndofs: usize::MAX,
            pos_forces: DVector::zeros(0),
            gen_forces: DVector::zeros(0),
            guard_v: DVector::zeros(0),
            guard_f: DVector::zeros(0),
            guard_f_pos: DVector::zeros(0),
            guard_a: DVector::zeros(0),
            guard_ma: DVector::zeros(0),
            guard_mv: DVector::zeros(0),
        }
    }

    /// Resize the workspace so it is enough for `nlinks` links.
    pub fn resize(&mut self, nlinks: usize, ndofs: usize) {
        self.accs.resize(nlinks, RigidBodyVelocity::zero());
        self.ndofs_vec = DVector::zeros(ndofs);
        self.link_active_dofs.clear();
    }
}
