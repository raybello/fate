//! Playtest builds' start-up settings (FATE-116), shared by both clients.

/// `data/playtest.ron`: what playtest builds start (FATE-116).
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playtest {
    /// Format version (1).
    pub version: u32,
    /// Scene ids in order of preference; the first that exists is played.
    pub scenes: Vec<String>,
    /// Drive the scene's vehicle.
    pub play: bool,
    /// Start at the title menu.
    pub title_menu: bool,
    /// The title menu's mission rows, in story order (FATE-53).
    #[serde(default)]
    pub missions: Vec<PlaytestMission>,
}

/// One mission row on the playtest title menu (FATE-53).
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaytestMission {
    /// The row's label.
    pub label: String,
    /// The scene it starts.
    pub scene: String,
}

impl Playtest {
    /// The compiled-in `data/playtest.ron`.
    pub fn builtin() -> Self {
        ron::from_str(include_str!("../../../data/playtest.ron"))
            .expect("data/playtest.ron is valid")
    }

    /// The first listed scene this build has.
    pub fn scene(&self) -> String {
        let ids = registered();
        self.scenes
            .iter()
            .find(|s| ids.contains(&s.as_str()))
            .cloned()
            .unwrap_or_else(|| "smoke.pickup_art".into())
    }

    /// The mission rows whose scenes this build has: (label, scene id).
    pub fn mission_rows(&self) -> Vec<(String, String)> {
        let ids = registered();
        self.missions
            .iter()
            .filter(|m| ids.contains(&m.scene.as_str()))
            .map(|m| (m.label.clone(), m.scene.clone()))
            .collect()
    }
}

fn registered() -> Vec<&'static str> {
    fate_game::scenarios::registry()
        .iter()
        .map(|(id, _, _)| *id)
        .collect()
}
