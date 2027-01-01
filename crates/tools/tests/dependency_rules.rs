//! Checks the internal crate dependency graph against the rules in
//! `docs/architecture/overview.md` (conventions page 05).

use std::collections::{BTreeMap, BTreeSet};

use cargo_metadata::{DependencyKind, MetadataCommand};

/// Direct internal dependencies each crate is allowed to have.
fn allowed() -> BTreeMap<&'static str, &'static [&'static str]> {
    const CLIENT: &[&str] = &[
        "fate-core",
        "fate-sim",
        "fate-world",
        "fate-game",
        "fate-net",
        "fate-render",
        "fate-audio",
        "fate-ui",
        "fate-meta",
        "fate-meta-memory",
        // The player's own lobby on SpacetimeDB (FATE-60): my_ticket,
        // my_items and my_garage pushed to the client.
        "fate-meta-spacetime",
        "fate-transport",
        "fate-pak",
    ];
    // Both clients link the shared client crate (FATE-157).
    const CLIENT_APP: &[&str] = &[
        "fate-client",
        "fate-core",
        "fate-sim",
        "fate-world",
        "fate-game",
        "fate-net",
        "fate-render",
        "fate-audio",
        "fate-ui",
        "fate-meta",
        "fate-meta-memory",
        "fate-meta-spacetime",
        "fate-transport",
        "fate-pak",
    ];
    // The native client also opens replays (FATE-64's viewer); it is never
    // built for the web, so zstd stays out of the wasm.
    const NATIVE: &[&str] = &[
        "fate-core",
        "fate-sim",
        "fate-world",
        "fate-game",
        "fate-net",
        "fate-render",
        "fate-audio",
        "fate-ui",
        "fate-meta",
        "fate-meta-memory",
        // The online lobby on SpacetimeDB (FATE-60).
        "fate-meta-spacetime",
        "fate-transport",
        "fate-replay",
        "fate-pak",
        "fate-client",
    ];
    const SERVER: &[&str] = &[
        "fate-core",
        "fate-sim",
        "fate-world",
        "fate-game",
        "fate-net",
        "fate-replay",
        "fate-meta",
        "fate-meta-memory",
        "fate-meta-spacetime",
        "fate-transport",
    ];
    const TOOLS: &[&str] = &[
        "fate-core",
        "fate-sim",
        "fate-world",
        "fate-game",
        "fate-net",
        "fate-replay",
        "fate-meta",
        "fate-meta-memory",
        "fate-meta-spacetime",
        "fate-meshopt",
        "fate-pak",
        // `fate-tools dev-match`'s rival player joins matches (FATE-60).
        "fate-transport",
    ];
    BTreeMap::from([
        ("fate-core", &[][..]),
        ("fate-sim", &["fate-core"][..]),
        ("fate-world", &["fate-core", "fate-sim"][..]),
        (
            "fate-game",
            &["fate-core", "fate-sim", "fate-world", "fate-meta"][..],
        ),
        (
            "fate-net",
            &[
                "fate-core",
                "fate-sim",
                "fate-game",
                "fate-world",
                "fate-meta",
            ][..],
        ),
        // The replay format, for servers, tools and the native client's
        // replay viewer. The web client leaves it out, which keeps zstd's C
        // code out of the wasm build.
        ("fate-replay", &["fate-core", "fate-world", "fate-game"][..]),
        ("fate-render", &["fate-core", "fate-world"][..]),
        ("fate-audio", &["fate-core"][..]),
        ("fate-ui", &["fate-core"][..]),
        // Persistence (FATE-42): the interface has no internal deps, and
        // each adapter depends only on it.
        ("fate-meta", &[][..]),
        ("fate-meta-memory", &["fate-meta"][..]),
        ("fate-meta-spacetime", &["fate-meta"][..]),
        // The dev identity provider (FATE-99): nothing of ours.
        ("fate-auth", &[][..]),
        // Transport (FATE-55): sockets for the fate-net protocol.
        ("fate-transport", &["fate-core", "fate-net"][..]),
        // Mesh optimisation for the asset import flow (FATE-127): no
        // internal deps, so any tool can run it.
        ("fate-meshopt", &[][..]),
        // The asset pack (FATE-65): the tools build it, the clients read it.
        ("fate-pak", &[][..]),
        // The shared client (FATE-157): the demo scene, screens and saves.
        ("fate-client", CLIENT),
        ("fate-client-web", CLIENT_APP),
        // The browser's lobby, a wasm module of its own (FATE-60).
        ("fate-lobby-web", &["fate-meta", "fate-meta-spacetime"][..]),
        ("fate-client-native", NATIVE),
        ("fate-server-activity", SERVER),
        ("fate-server-world", SERVER),
        // The tools also run the asset import flow (FATE-127).
        ("fate-tools", TOOLS),
    ])
}

/// Crates that must never reach render, audio or ui, even transitively.
const HEADLESS: &[&str] = &["fate-server-activity", "fate-server-world", "fate-tools"];
const CLIENT_ONLY: &[&str] = &["fate-client", "fate-render", "fate-audio", "fate-ui"];

fn internal_graph() -> BTreeMap<String, BTreeSet<String>> {
    let meta = MetadataCommand::new()
        .no_deps()
        .exec()
        .expect("cargo metadata");
    let members: BTreeSet<String> = meta.packages.iter().map(|p| p.name.to_string()).collect();
    meta.packages
        .iter()
        .map(|p| {
            let deps = p
                .dependencies
                .iter()
                .filter(|d| d.kind == DependencyKind::Normal && members.contains(&d.name))
                .map(|d| d.name.clone())
                .collect();
            (p.name.to_string(), deps)
        })
        .collect()
}

#[test]
fn direct_dependencies_follow_the_rules() {
    let rules = allowed();
    for (krate, deps) in internal_graph() {
        let ok = rules
            .get(krate.as_str())
            .unwrap_or_else(|| panic!("{krate} has no dependency rule; add one"));
        for dep in deps {
            assert!(
                ok.contains(&dep.as_str()),
                "{krate} may not depend on {dep}"
            );
        }
    }
}

#[test]
fn headless_crates_never_reach_client_only_crates() {
    let graph = internal_graph();
    for root in HEADLESS {
        let mut seen = BTreeSet::new();
        let mut stack = vec![root.to_string()];
        while let Some(k) = stack.pop() {
            for dep in graph.get(&k).into_iter().flatten() {
                assert!(
                    !CLIENT_ONLY.contains(&dep.as_str()),
                    "{root} reaches {dep} through {k}"
                );
                if seen.insert(dep.clone()) {
                    stack.push(dep.clone());
                }
            }
        }
    }
}
