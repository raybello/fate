//! `test.camp` (FATE-52): Mission 1's map resumed after Mission 1, on the
//! camp pad, with the camp unlocked and given water, so every camp build
//! stands: the garage bay and its shelf on the pad, the grid pylon, the
//! smelter, and Mission 1's workbench, tent and seed. For the camp's
//! captures (native and web) and playtesting; nothing is scripted.

use fate_core::{App, InputFrame, Tick};

use super::{FirstHost, Scenario};
use crate::mission;
use crate::settlement::{Settlements, Utility};

/// See the module docs.
#[derive(Default)]
pub struct Camp(FirstHost);

impl Scenario for Camp {
    fn id(&self) -> &'static str {
        "test.camp"
    }
    fn models(&self) -> Option<super::SceneModels> {
        Some(super::first_host::m1_models())
    }
    fn description(&self) -> &'static str {
        "the settlement camp after Mission 1, with water: every camp build stands (FATE-52)"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        self.0.build(app, seed);
        let mut save = mission::save_file(&app.world);
        save.unlocks.insert("camp".into());
        let run = app.world.resource::<mission::MissionRun>();
        let (id, beats) = (run.def.id.clone(), run.def.beats.len() as u32);
        let m = save.missions.entry(id).or_default();
        m.complete = true;
        m.checkpoint_beat = beats.saturating_sub(1);
        m.checkpoint_area = "camp_pad".into();
        let mut camp = Settlements::default();
        camp.grant_camp(Utility::Water);
        save.settlements = camp.0;
        mission::resume(app, &save);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        self.0.inputs(tick)
    }
    fn view(&self) -> super::SceneView {
        // Mission 1's map, so plain ground like the mission: no collider
        // debug tint (FATE-53 playtest QA, finding 11).
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::default()
        }
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(Camp::default()),
    ]
}
