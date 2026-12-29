//! `--workbench-capture <dir>` (FATE-136): the workbench screen headless,
//! a full craft through the solo store. Writes:
//!
//! - `<dir>/workbench-craft.gif`: the screen opening on the Craft tab, the Uncommon armour sheet's pattern
//!   offer chosen, its perk changed, the craft confirmed and made, then the
//!   Parts tab and a tune of the new sheet; 800 × 450 at 8 fps, rendered at
//!   1600 × 900 and halved;
//! - `workbench-offer.png`, `workbench-confirm.png`, `workbench-made.png`
//!   and `workbench-tuned.png`: stills of those moments.
//!
//! The scene is `test.craft.fit` (the pickup at the camp workbench) with a
//! solo store in memory. The account's state comes the way a player's
//! does: a pre-store save with three Uncommon armour sheets and materials
//! is imported once; the three are dismantled through the store, which
//! unlocks the pattern with their perks; and the Water Works is contributed
//! through the store, which gives the Smelter. Every frame advances a fixed
//! step, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use fate_game::garage::store::{Keys, StoreGarage};
use fate_game::items::{Inventory, ItemInstance, PerkRoll, Rarity};
use fate_game::save::{MemoryStore, SaveFile, SaveStore};
use fate_meta::wire::Call;
use fate_render::{RenderConfig, Renderer};

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;
use crate::demo::solo_meta::SlotStorage;

const W: u32 = 1600;
const H: u32 = 900;
const FPS: u32 = 8;

const PERKS: [&str; 3] = [
    "perk.panel.hardened",
    "perk.panel.light_alloy",
    "perk.panel.composite",
];

/// The account's state: the import, three dismantles, the Water Works.
fn set_up(d: &mut Demo) -> Result<()> {
    let mut inv = d.app.world.resource::<Inventory>().clone();
    for p in PERKS {
        inv.add_item(ItemInstance {
            instance_id: 0,
            archetype: "panel.armour_sheet".into(),
            rarity: Rarity::Uncommon,
            perks: vec![PerkRoll {
                column: 0,
                perk_id: p.into(),
            }],
            health: 1.0,
            flags: 0,
        });
    }
    for (m, g) in [
        ("mat.scrap_steel", 260_000),
        ("mat.copper_wire", 46_000),
        ("mat.polymer", 25_000),
        ("mat.aluminium", 10_000),
    ] {
        *inv.materials.entry(m.into()).or_default() += g;
    }
    let mut save = SaveFile::new(inv);
    save.meta_imported = false;
    let mut saves = MemoryStore::default();
    saves
        .store(&d.save_slot(), &save)
        .map_err(|e| anyhow!("{e}"))?;
    d.attach_save(Box::new(saves)).map_err(anyhow::Error::msg)?;
    d.attach_meta(
        Box::new(SlotStorage::new(
            Box::new(MemoryStore::default()),
            "profile-0",
        )),
        "profile-0",
    )
    .map_err(anyhow::Error::msg)?;
    d.with_meta(|w, m| -> Result<()> {
        let sheets: Vec<u64> = w
            .resource::<Inventory>()
            .items
            .iter()
            .filter(|i| i.archetype == "panel.armour_sheet" && i.rarity == Rarity::Uncommon)
            .map(|i| i.instance_id)
            .collect();
        anyhow::ensure!(sheets.len() >= 3, "imported {} sheets", sheets.len());
        let local = fate_game::inventory_store::local(w);
        w.resource_scope(
            |w, mut g: bevy_ecs::world::Mut<fate_game::garage::Garage>| {
                let mut inv = w.resource_mut::<Inventory>();
                let mut sg = StoreGarage {
                    garage: &mut g,
                    inventory: &mut inv,
                    cx: fate_game::garage::roster::Context {
                        rules: fate_game::garage::GarageRules::builtin(),
                        lib: fate_game::garage::library(),
                        tier: 0,
                    },
                    store: m,
                    keys: Keys::solo(),
                    local,
                };
                for id in &sheets[..3] {
                    sg.dismantle(*id).map_err(|e| anyhow!("dismantle: {e}"))?;
                }
                Ok::<(), anyhow::Error>(())
            },
        )?;
        let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
        let project = fate_meta::ProjectId::of("project.water_works");
        let mats: Vec<(fate_meta::MaterialId, u32)> = catalog.projects[&project]
            .needs
            .iter()
            .map(|(m, g)| (*m, *g as u32))
            .collect();
        let req = m.next_req();
        m.call(Call::Contribute { req, project, mats })
            .map_err(|e| anyhow!("contribute: {e}"))?;
        fate_game::inventory_store::refresh_world(w, m).map_err(|e| anyhow!("{e}"))?;
        Ok(())
    })
    .ok_or_else(|| anyhow!("no solo store"))??;
    Ok(())
}

pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.craft.fit", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // The scene's own script (craft, fit, drive, repair) runs first,
    // before the store is attached.
    d.app.step_ticks(900);
    set_up(&mut d)?;
    // Which row is the armour sheet's Uncommon offer.
    let row = {
        let mut st = crate::demo::workbench_view::WorkbenchState::default();
        let v = d.workbench_view(&mut st);
        v.crafts
            .iter()
            .position(|c| c.pattern && c.name.contains("Armour") && c.rarity == "Uncommon")
            .ok_or_else(|| anyhow!("no Uncommon armour sheet offer: {:?}", v.crafts))?
    };
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;

    let name = "workbench-craft.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    // The script: (frame, key) presses, released on the next frame.
    let open = FPS * 2;
    let mut presses: Vec<(u32, &str)> = vec![];
    let mut k = open + FPS;
    for _ in 0..row {
        presses.push((k, "ArrowDown"));
        k += 3;
    }
    let offer = k + FPS;
    presses.push((offer, "ArrowRight"));
    let confirm = offer + FPS;
    presses.push((confirm, "Enter"));
    let craft = confirm + FPS + FPS / 2;
    presses.push((craft, "Enter"));
    // The craft's time (8 s) passes at 4 s a frame of sim time.
    let made = craft + FPS * 3;
    let parts = made + FPS * 2;
    presses.push((parts, "Shift"));
    // The new sheet is the last spare part.
    let tune = parts + FPS;
    for j in 0..8 {
        presses.push((tune + j, "ArrowDown"));
    }
    presses.push((tune + 10, "E"));
    presses.push((tune + 10 + FPS, "E"));
    let end = tune + 10 + FPS * 3;
    let shots = [
        (offer + FPS - 1, "workbench-offer.png"),
        (confirm + FPS, "workbench-confirm.png"),
        (made + FPS, "workbench-made.png"),
        (end - 1, "workbench-tuned.png"),
    ];
    let dt = 1.0 / f64::from(FPS);
    let mut prev: Option<Vec<u8>> = None;
    let mut held: Vec<&str> = vec![];
    for f in 0..end {
        if f == open {
            ui.open_screen("workbench").map_err(anyhow::Error::msg)?;
        }
        for key in held.drain(..) {
            ui.key(key, false);
        }
        for (_, key) in presses.iter().filter(|(at, _)| *at == f) {
            ui.key(key, true);
            held.push(key);
        }
        // While crafting, time runs fast so the 8 s craft fits the GIF:
        // four frames of play for each one captured.
        if (craft + 1..made).contains(&f) {
            for _ in 0..3 {
                ui.begin(dt as f32, 0.0);
                let mut fr = d.frame(&mut r, dt, "");
                ui.end(&mut r, &mut fr, &mut d);
            }
        }
        ui.begin(dt as f32, 0.0);
        let mut fr = d.frame(&mut r, dt, "");
        ui.end(&mut r, &mut fr, &mut d);
        let img = r.capture(fr);
        if let Some((_, n)) = shots.iter().find(|(at, _)| *at == f) {
            crate::save_png(&out.join(n), &img)?;
            println!("wrote {}", out.join(n).display());
        }
        let px = crate::garage_capture::halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => crate::garage_capture::changed(p, &px, w),
        };
        let (x, y, rw, rh) = rect.unwrap_or((0, 0, 1, 1));
        let mut crop = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let s = ((row * w + x) * 4) as usize;
            crop.extend_from_slice(&px[s..s + (rw * 4) as usize]);
        }
        let mut frame = gif::Frame::from_rgba_speed(rw as u16, rh as u16, &mut crop, 10);
        frame.left = x as u16;
        frame.top = y as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
        prev = Some(px);
    }
    drop(enc);
    println!("wrote {}", out.join(name).display());
    Ok(())
}
