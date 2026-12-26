//! Colliders prepared ahead of time (FATE-29).
//!
//! Building a collider's engine geometry can be expensive: Rapier builds a
//! bounding-volume tree for every triangle mesh, about 0.4 ms for a 2,000
//! triangle terrain chunk. [`PreparedCollider::new`] does that work on any
//! thread, so a job can build it and the main thread only inserts it with
//! [`PhysicsWorld::add_prepared_collider`](crate::PhysicsWorld::add_prepared_collider).
//! The result is identical to [`add_collider`](crate::PhysicsWorld::add_collider)
//! with the same description.

use crate::types::ColliderDesc;

/// A collider description plus, for backends that support it, its engine
/// geometry built in advance.
#[derive(Clone)]
pub struct PreparedCollider {
    /// The description it was built from.
    pub desc: ColliderDesc,
    #[cfg(feature = "rapier")]
    pub(crate) rapier: Option<rapier3d::geometry::SharedShape>,
}

impl std::fmt::Debug for PreparedCollider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedCollider")
            .field("desc", &self.desc)
            .finish_non_exhaustive()
    }
}

impl PreparedCollider {
    /// Builds the engine geometry for `desc`. Pure and thread-safe.
    pub fn new(desc: ColliderDesc) -> Self {
        Self {
            #[cfg(feature = "rapier")]
            rapier: Some(crate::rapier_world::RapierWorld::shared_shape(&desc.shape)),
            desc,
        }
    }
}
