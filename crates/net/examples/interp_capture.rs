//! The FATE-58 visual check as a GIF: nine remote vehicles of the synthetic
//! match, drawn from snapshots that crossed `sim_link` at 100 ms ± 20 ms
//! with 2 % loss. Left, from above: the server's path (grey) and the drawn
//! vehicle (coloured) with its heading. Right: vehicle 3's body lean on its
//! suspension, from the side (pitch) and from behind (roll), 5× exaggerated.
//!
//! `cargo run --release -p fate-net --example interp_capture -- docs/assets/net/interp.gif`

use std::collections::VecDeque;

use fate_core::Vec3;
use fate_net::interp::{InterpConfig, RemoteVehicles};
use fate_net::messages::Input;
use fate_net::predict::TICK_US;
use fate_net::session::{ClientConn, ClientIncoming, ServerConn};
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_net::{NetConfig, NetEntity, NetId, synth};

const W: usize = 480;
const H: usize = 240;
const N: u32 = 10;

struct Frame {
    drawn: Vec<([f64; 3], f32)>,
    truth: Vec<[f64; 3]>,
    pitch: f32,
    roll: f32,
}

fn put(img: &mut [u8], x: i32, y: i32, c: u8) {
    if (0..W as i32).contains(&x) && (0..H as i32).contains(&y) {
        img[y as usize * W + x as usize] = c;
    }
}

fn disc(img: &mut [u8], cx: f32, cy: f32, r: f32, c: u8) {
    let r2 = r * r;
    for y in (cy - r) as i32..=(cy + r) as i32 {
        for x in (cx - r) as i32..=(cx + r) as i32 {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            if dx * dx + dy * dy <= r2 {
                put(img, x, y, c);
            }
        }
    }
}

fn line(img: &mut [u8], a: (f32, f32), b: (f32, f32), c: u8) {
    let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as i32).max(1);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        put(
            img,
            (a.0 + (b.0 - a.0) * t) as i32,
            (a.1 + (b.1 - a.1) * t) as i32,
            c,
        );
    }
}

/// A rectangle of half size (hw, hh) at (cx, cy), turned by `a`.
fn rect(img: &mut [u8], cx: f32, cy: f32, hw: f32, hh: f32, a: f32, c: u8) {
    let (s, co) = a.sin_cos();
    let p = |x: f32, y: f32| (cx + x * co - y * s, cy + x * s + y * co);
    let k = [p(-hw, -hh), p(hw, -hh), p(hw, hh), p(-hw, hh)];
    for i in 0..4 {
        line(img, k[i], k[(i + 1) % 4], c);
    }
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "interp.gif".into());
    let cfg = NetConfig::builtin();
    let icfg = InterpConfig::builtin();
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut down = SimLink::new(LinkConfig::CI, 7);
    let mut remote = RemoteVehicles::new(&icfg, cfg.snapshot_every_ticks);
    let mut frames = Vec::new();
    let (mut tick, mut next_tick, mut next_frame, mut now) = (0u32, TICK_US, 5_000.0, 0u64);
    let mut buf = Vec::new();
    while now < 8_000_000 {
        now += 500;
        while now as f64 >= next_tick {
            next_tick += TICK_US;
            tick += 1;
            if tick.is_multiple_of(cfg.snapshot_every_ticks) {
                let world: Vec<NetEntity> = (0..N)
                    .map(|i| {
                        NetEntity::quantise(
                            &synth::vehicle_state_at(i, f64::from(tick) / 60.0),
                            &cfg,
                        )
                    })
                    .collect();
                buf.clear();
                server.write_snapshot(tick, &world, &synth::observer(&world, 0), &cfg, &mut buf);
                for d in &buf {
                    down.send(now, d);
                }
            }
        }
        while let Some(d) = down.poll(now) {
            if let Ok(ClientIncoming::Snapshot { tick: t, complete }) = client.receive(&d, &cfg) {
                remote.on_records(t, client.fresh(), Some(NetId(0)), &cfg);
                if complete && let Some(v) = client.view(t) {
                    remote.on_view(t, v, now);
                }
            }
        }
        if now.is_multiple_of(16_000) {
            let a = client.write_input(
                &Input {
                    view_tick: None,
                    first_tick: 0,
                    frames: vec![Default::default()],
                },
                &cfg,
            );
            server.receive(&a, &cfg).unwrap();
        }
        if now as f64 >= next_frame {
            // 30 frames a second in the GIF.
            next_frame += 2.0 * TICK_US;
            let Some(rt) = remote.clock.render_tick(now) else {
                continue;
            };
            let mut f = Frame {
                drawn: Vec::new(),
                truth: Vec::new(),
                pitch: 0.0,
                roll: 0.0,
            };
            remote.update(
                now,
                2.0 / 60.0,
                |_, _| None,
                |id, p| {
                    let fwd = p.chassis_rot * Vec3::Z;
                    f.drawn.push((p.pos, fwd.x.atan2(fwd.z)));
                    if id == NetId(3) {
                        f.pitch = p.wobble.pitch;
                        f.roll = p.wobble.roll;
                    }
                    let s = synth::vehicle_state_at(id.0, rt / 60.0);
                    f.truth.push([
                        s.pos.chunk[0] as f64 * 16.0 + f64::from(s.pos.local[0]),
                        0.0,
                        s.pos.chunk[2] as f64 * 16.0 + f64::from(s.pos.local[2]),
                    ]);
                },
            );
            if now > 4_000_000 {
                frames.push(f);
            }
        }
    }
    // Colours: 0 background, 1 grey (server path), 2 white, 3.. vehicles.
    let mut pal = vec![18, 20, 28, 110, 110, 120, 235, 235, 235];
    for i in 0..9 {
        let h = i as f32 / 9.0 * 6.0;
        let (r, g, b) = match h as u32 {
            0 => (1.0, h.fract(), 0.0),
            1 => (1.0 - h.fract(), 1.0, 0.0),
            2 => (0.0, 1.0, h.fract()),
            3 => (0.0, 1.0 - h.fract(), 1.0),
            4 => (h.fract(), 0.0, 1.0),
            _ => (1.0, 0.0, 1.0 - h.fract()),
        };
        pal.extend([
            (r * 200.0 + 55.0) as u8,
            (g * 200.0 + 55.0) as u8,
            (b * 200.0 + 55.0) as u8,
        ]);
    }
    let file = std::fs::File::create(&out).expect("create gif");
    let mut enc = gif::Encoder::new(file, W as u16, H as u16, &pal).expect("gif");
    enc.set_repeat(gif::Repeat::Infinite).unwrap();
    let (ox, oz) = (1000.0 * 16.0, -2000.0 * 16.0);
    let scale = 1.7f32; // px per m
    let mut trail: Vec<VecDeque<(f32, f32)>> = vec![VecDeque::new(); 9];
    for f in &frames {
        let mut img = vec![0u8; W * H];
        for (i, t) in f.truth.iter().enumerate() {
            let (x, y) = (
                120.0 + (t[0] - ox) as f32 * scale,
                120.0 + (t[2] - oz) as f32 * scale,
            );
            trail[i].push_back((x, y));
            if trail[i].len() > 40 {
                trail[i].pop_front();
            }
            for p in &trail[i] {
                put(&mut img, p.0 as i32, p.1 as i32, 1);
            }
        }
        for (i, (p, heading)) in f.drawn.iter().enumerate() {
            let (x, y) = (
                120.0 + (p[0] - ox) as f32 * scale,
                120.0 + (p[2] - oz) as f32 * scale,
            );
            rect(&mut img, x, y, 2.0, 4.0, -heading, 3 + i as u8);
            disc(&mut img, x, y, 1.5, 3 + i as u8);
        }
        // Lean of vehicle 3, 5× exaggerated: side view (pitch), rear (roll).
        line(&mut img, (260.0, 100.0), (470.0, 100.0), 1);
        rect(&mut img, 310.0, 80.0, 40.0, 10.0, 5.0 * f.pitch, 5);
        disc(&mut img, 280.0, 100.0, 7.0, 2);
        disc(&mut img, 340.0, 100.0, 7.0, 2);
        line(&mut img, (260.0, 200.0), (470.0, 200.0), 1);
        rect(&mut img, 410.0, 180.0, 22.0, 12.0, 5.0 * f.roll, 5);
        disc(&mut img, 392.0, 200.0, 7.0, 2);
        disc(&mut img, 428.0, 200.0, 7.0, 2);
        let mut fr = gif::Frame::from_indexed_pixels(W as u16, H as u16, img, None);
        fr.delay = 3; // 1/100 s units: about 30 fps
        enc.write_frame(&fr).unwrap();
    }
    eprintln!("wrote {out}: {} frames", frames.len());
}
