//! Cutscenes: the cinema state each frame and the cutscene preview.

use super::*;

/// A cutscene scrubbed by hand: the scene does not step, the camera and
/// subtitles follow the scrub time.
pub struct CutscenePreview {
    /// The timeline.
    pub timeline: &'static fate_game::cutscene::Timeline,
    /// Its anchor area.
    pub frame: fate_game::cutscene::AreaFrame,
    /// Scrub time, s.
    pub t: f32,
    /// Advancing in real time.
    pub playing: bool,
}

impl Demo {
    /// The cutscene layer for this frame (FATE-37): letterbox, subtitle,
    /// skip progress and the contextual hint.
    pub(super) fn update_cinema(&mut self, dt: f32) -> fate_ui::cinema::CinemaState {
        use fate_ui::cinema::{CinemaState, ease_bars};
        if let Some(p) = &self.preview {
            self.letterbox = 1.0;
            return CinemaState {
                letterbox: 1.0,
                subtitle: p.timeline.subtitle_at(p.t).map(String::from),
                skip: None,
                skip_button: "E".into(),
                hint: None,
            };
        }
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let m = mission::hud(&self.app.world, alpha).unwrap_or_default();
        self.letterbox = ease_bars(self.letterbox, m.letterbox, dt);
        CinemaState {
            letterbox: self.letterbox,
            subtitle: m.subtitle,
            skip: m.letterbox.then_some(m.skip),
            skip_button: "E".into(),
            hint: if m.letterbox {
                None
            } else {
                // The objective's own hint, else its cue's (FATE-158).
                m.hint.or_else(|| {
                    fate_game::objective_cues::hint_line(&self.cues.targets).map(String::from)
                })
            },
        }
    }

    /// Starts a cutscene preview of timeline `id` (FATE-37): the mission
    /// jumps to the beat that plays it, and the scene freezes there while
    /// the timeline is scrubbed from `at` seconds.
    pub fn preview_cutscene(&mut self, id: &str, at: f32) -> Result<(), String> {
        let t = fate_game::cutscene::get(id).ok_or_else(|| format!("no cutscene {id:?}"))?;
        let run = self
            .app
            .world
            .get_resource::<mission::MissionRun>()
            .ok_or("this scene has no mission")?
            .clone();
        let beat = run
            .def
            .beats
            .iter()
            .position(|b| {
                b.events
                    .iter()
                    .any(|e| matches!(e, mission::EventDef::Cutscene(c) if c == id))
            })
            .ok_or_else(|| format!("{id} is not in {}", run.def.id))?;
        if beat > 0 {
            // Resume at that beat, standing in its cutscene's anchor area.
            let mut save = mission::save_file(&self.app.world);
            save.missions.insert(
                run.def.id.clone(),
                fate_game::save::MissionSave {
                    checkpoint_beat: beat as u32,
                    checkpoint_area: if t.anchor == "seed" {
                        "site".into()
                    } else {
                        t.anchor.clone()
                    },
                    loadout: Vec::new(),
                    complete: false,
                    project: Default::default(),
                },
            );
            mission::resume(&mut self.app, &save);
            // One tick fires the beat's spawns and starts the scene.
            self.app.step_ticks(1);
        }
        let frame = run.areas[&t.anchor].frame;
        self.preview = Some(CutscenePreview {
            timeline: t,
            frame,
            t: at,
            playing: true,
        });
        Ok(())
    }
}
