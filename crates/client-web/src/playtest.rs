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
}

impl Playtest {
    /// The compiled-in `data/playtest.ron`.
    pub fn builtin() -> Self {
        ron::from_str(include_str!("../../../data/playtest.ron"))
            .expect("data/playtest.ron is valid")
    }

    /// The first listed scene this build has.
    pub fn scene(&self) -> String {
        let ids: Vec<&str> = fate_game::scenarios::registry()
            .iter()
            .map(|(id, _, _)| *id)
            .collect();
        self.scenes
            .iter()
            .find(|s| ids.contains(&s.as_str()))
            .cloned()
            .unwrap_or_else(|| "smoke.pickup_art".into())
    }
}
