//! The headless simulation host: one scenario, stepped a tick at a time from
//! player inputs, with no client crate and no clock. `fate-sim-run` and the
//! servers drive a world through this, so a server run and a replay of its
//! inputs take the same path.

use bevy_ecs::prelude::World;
use fate_core::hash::StateHasher;
use fate_core::presentation::Headless;
use fate_core::{App, CurrentInputs, InputFrame, Tick};
use fate_sim::PhysicsWorld;

use crate::physics::Physics;
use crate::scenarios::{self, Scenario};

/// The state hash recorded in `.hashes` files and input logs: xxh3-64 over
/// the completed tick count and the physics world's own state hash (0 when
/// there is no physics world).
///
/// `completed` is passed in because a system at the end of a tick runs before
/// [`Tick`] advances.
pub fn tick_hash(world: &World, completed: u32) -> u64 {
    let physics = world
        .get_resource::<Physics>()
        .map_or(0, |p| p.world.state_hash());
    let mut h = StateHasher::new();
    h.u32(completed).u64(physics);
    h.finish()
}

/// A scenario built into an [`App`], stepped from outside.
pub struct SimHost {
    /// The simulated world and its schedules.
    pub app: App,
    scenario: Box<dyn Scenario>,
}

impl SimHost {
    /// Builds scenario `id` with `seed`, or `None` if no scenario has that id.
    pub fn new(id: &str, seed: u64) -> Option<Self> {
        Some(Self::from_scenario(scenarios::make(id)?, seed))
    }

    /// [`Self::new`] for a server: effects, sounds and audio cues are left out
    /// ([`Headless`]). The state hashes are the same.
    pub fn headless(id: &str, seed: u64) -> Option<Self> {
        let mut app = App::new();
        app.world.insert_resource(Headless);
        Some(Self::build(app, scenarios::make(id)?, seed))
    }

    /// Builds `scenario` with `seed`.
    pub fn from_scenario(scenario: Box<dyn Scenario>, seed: u64) -> Self {
        Self::build(App::new(), scenario, seed)
    }

    fn build(mut app: App, mut scenario: Box<dyn Scenario>, seed: u64) -> Self {
        scenario.build(&mut app, seed);
        Self { app, scenario }
    }

    /// Players per input frame.
    pub fn players(&self) -> u8 {
        self.scenario.players()
    }

    /// The scenario's scripted inputs for the next tick, for runs with no
    /// player behind them. Call it once per tick: scripts may keep state.
    pub fn scripted_inputs(&mut self) -> Vec<InputFrame> {
        self.scenario.inputs(self.app.tick())
    }

    /// Runs one fixed tick with `inputs`, one frame per player slot.
    pub fn step(&mut self, inputs: Vec<InputFrame>) {
        self.app.world.insert_resource(CurrentInputs(inputs));
        self.app.step_ticks(1);
    }

    /// Completed ticks.
    pub fn tick(&self) -> Tick {
        self.app.tick()
    }

    /// The [`tick_hash`] after the last completed tick.
    pub fn hash(&self) -> u64 {
        tick_hash(&self.app.world, self.tick().0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaying_a_hosts_inputs_gives_the_same_hash_every_tick() {
        let mut live = SimHost::new("smoke.pickup1", 7).expect("scenario");
        let mut replay = SimHost::new("smoke.pickup1", 7).expect("scenario");
        for t in 0..60 {
            let inputs = live.scripted_inputs();
            assert_eq!(inputs.len(), usize::from(live.players()));
            live.step(inputs.clone());
            replay.step(inputs);
            assert_eq!(live.tick(), Tick(t + 1));
            assert_eq!(live.hash(), replay.hash(), "tick {}", t + 1);
        }
    }

    #[test]
    fn an_unknown_scenario_has_no_host() {
        assert!(SimHost::new("no.such.scene", 0).is_none());
    }
}
