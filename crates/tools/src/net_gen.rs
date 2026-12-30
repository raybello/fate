//! Reference tables for the wire protocol (FATE-54, spec 07b §1), from
//! `data/net.ron`: the quantisation of every snapshot field, the record's
//! bit layout, and a chart of bytes per snapshot by player count, measured
//! by encoding the synthetic match of `fate_net::synth`.

use std::fmt::Write as _;
use std::path::Path;

use fate_core::InputFrame;
use fate_net::messages::Input;
use fate_net::session::{ClientConn, ServerConn};
use fate_net::{NetConfig, synth};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

const SOURCE: &str = "<!-- Source: data/net.ron -->\n\n";

fn render_quant(c: &NetConfig) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str(SOURCE);
    t.push_str("| Field | Bits | Step | Range | Worst error |\n| --- | --- | --- | --- | --- |\n");
    let p = &c.position;
    let reach = |bits: u32, step: f64| ((1u64 << (bits - 1)) - 1) as f64 * step;
    let near = reach(p.bits, 0.001);
    let far_bits = p.bits - p.far_step_mm.trailing_zeros();
    let _ = writeln!(
        t,
        "| Position, within {} m | {} per axis | 1 mm | ±{near:.3} m around the reference chunk | 0.5 mm |",
        p.far_m, p.bits
    );
    let _ = writeln!(
        t,
        "| Position, beyond {} m | {far_bits} per axis | {} mm | ±{:.3} m | {:.1} mm |",
        p.far_m,
        p.far_step_mm,
        reach(far_bits, f64::from(p.far_step_mm) / 1000.0),
        0.5 + f64::from(p.far_step_mm) / 2.0
    );
    let _ = writeln!(
        t,
        "| Reference chunk | {} per axis, only when it changes | 16 m | ±{} chunks | exact |",
        p.chunk_bits,
        (1u32 << (p.chunk_bits - 1)) - 1
    );
    let rb = c.rotation.component_bits;
    let _ = writeln!(
        t,
        "| Rotation (smallest three) | 2 + 3 × {rb} = {} | 1/√2 ÷ {} | unit quaternions | under 0.1° |",
        2 + 3 * rb,
        (1u32 << (rb - 1)) - 1
    );
    let lv = &c.linear_velocity;
    let _ = writeln!(
        t,
        "| Linear velocity | 3 × {} (+32 per escaped axis) | {} m/s | ±{:.2} m/s, beyond: full f32 | {} m/s |",
        lv.bits,
        lv.step,
        reach(lv.bits, f64::from(lv.step)),
        lv.step / 2.0
    );
    let av = &c.angular_velocity;
    let _ = writeln!(
        t,
        "| Angular velocity | 3 × {} | {} rad/s | ±{:.2} rad/s, clamped | {} rad/s |",
        av.bits,
        av.step,
        reach(av.bits, f64::from(av.step)),
        av.step / 2.0
    );
    let w = &c.wheel;
    let _ = writeln!(
        t,
        "| Wheel count | 4 | | 0 to {} | exact |",
        w.max_wheels
    );
    let _ = writeln!(
        t,
        "| Wheel spin angle | {} | 1/{} turn | one turn | {:.2}° |",
        w.spin_bits,
        1u32 << w.spin_bits,
        180.0 / f64::from(1u32 << w.spin_bits)
    );
    let _ = writeln!(
        t,
        "| Wheel steer | {} | {:.4} rad | ±{} rad | {:.4} rad |",
        w.steer_bits,
        w.steer_max_rad / ((1u32 << (w.steer_bits - 1)) - 1) as f32,
        w.steer_max_rad,
        w.steer_max_rad / ((1u32 << (w.steer_bits - 1)) - 1) as f32 / 2.0
    );
    let _ = writeln!(
        t,
        "| Suspension compression | {} | {:.2} mm | 0 to {} m | {:.2} mm |",
        w.suspension_bits,
        w.suspension_max_m * 1000.0 / ((1u32 << w.suspension_bits) - 1) as f32,
        w.suspension_max_m,
        w.suspension_max_m * 500.0 / ((1u32 << w.suspension_bits) - 1) as f32
    );
    let e = &c.engine;
    let _ = writeln!(
        t,
        "| Engine rpm | {} | {:.1} rpm | 0 to {} | {:.1} rpm |",
        e.rpm_bits,
        e.rpm_max / ((1u32 << e.rpm_bits) - 1) as f32,
        e.rpm_max,
        e.rpm_max / ((1u32 << e.rpm_bits) - 1) as f32 / 2.0
    );
    let _ = writeln!(
        t,
        "| Gear | {} | 1 | reverse to {} | exact |",
        e.gear_bits,
        (1u32 << e.gear_bits) - 2
    );
    let pq = &c.parts;
    let _ = writeln!(
        t,
        "| Detached-parts mask | {} | | parts 0 to {} | exact |",
        pq.mask_bits,
        pq.mask_bits - 1
    );
    let _ = writeln!(
        t,
        "| Vital part health | 4 (count) + {} each | 1/{} | up to {} parts, 0 to 1 | 1/{} |",
        pq.vital_health_bits,
        (1u32 << pq.vital_health_bits) - 1,
        pq.max_vital,
        2 * ((1u32 << pq.vital_health_bits) - 1)
    );
    t.push_str("\n| Detail level | Within | Velocity | Wheels | Engine | Parts |\n| --- | --- | --- | --- | --- | --- |\n");
    let yes = |b: bool| if b { "✓" } else { "" };
    for (i, l) in c.detail.iter().enumerate() {
        let within = if l.within_m >= 100_000.0 {
            "beyond".to_string()
        } else {
            format!("{} m", l.within_m)
        };
        let _ = writeln!(
            t,
            "| {i}: {} | {within} | {} | {} | {} | {} |",
            l.name,
            yes(l.velocity),
            yes(l.wheels),
            yes(l.engine),
            yes(l.parts)
        );
    }
    let _ = writeln!(
        t,
        "\nRates: snapshots every {} ticks ({} Hz), OwnVehicleState every {} ticks ({} Hz), {} InputFrames per input packet. Datagrams of {} bytes or less; a full snapshot may take {}. Baseline ring {} snapshots; nothing acked for {} ticks means a full snapshot.",
        c.snapshot_every_ticks,
        60 / c.snapshot_every_ticks,
        c.own_state_every_ticks,
        60 / c.own_state_every_ticks,
        c.input_redundancy,
        c.datagram_bytes,
        c.burst_datagrams,
        c.baseline_ring,
        c.full_after_ticks
    );
    GeneratedFile {
        path: format!("{GENERATED_DIR}/net-quant.md"),
        contents: t,
    }
}

/// Bytes of a full snapshot and the mean steady-state one, per client, for
/// an `n`-player match.
fn bytes_for(n: u32, c: &NetConfig) -> (f64, f64, usize) {
    let mut server = ServerConn::new(c);
    let mut client = ClientConn::new(c);
    let mut out = Vec::new();
    let ack = Input { view_tick: None,
        first_tick: 0,
        frames: vec![InputFrame::default()],
    };
    let (mut full, mut steady, mut runs, mut datagrams) = (0.0, 0.0, 0, 0);
    for s in 0..31u32 {
        let tick = s * c.snapshot_every_ticks;
        let world = synth::world(n, tick, c);
        out.clear();
        let st = server.write_snapshot(tick, &world, &synth::observer(&world, 0), c, &mut out);
        for d in &out {
            let _ = client.receive(d, c);
        }
        let a = client.write_input(&ack, c);
        let _ = server.receive(&a, c);
        if s == 0 {
            full = st.bytes as f64;
            datagrams = st.datagrams;
        } else {
            steady += st.bytes as f64;
            runs += 1;
        }
    }
    (full, steady / f64::from(runs), datagrams)
}

fn render_chart(c: &NetConfig) -> GeneratedFile {
    let mut pts = Vec::new();
    let mut table = String::from(BANNER);
    table.push_str(SOURCE);
    table.push_str("| Players | Full snapshot (bytes, datagrams) | Steady snapshot (bytes) | Downstream at 30 Hz (KB/s) |\n| --- | --- | --- | --- |\n");
    let hz = 60.0 / f64::from(c.snapshot_every_ticks);
    for n in [1u32, 2, 4, 6, 8, 10, 12, 15, 18, 20, 24, 27, 30] {
        let (full, steady, dg) = bytes_for(n, c);
        pts.push(format!("{{\"players\": {n}, \"kind\": \"full\", \"bytes\": {full:.0}}}"));
        pts.push(format!("{{\"players\": {n}, \"kind\": \"steady\", \"bytes\": {steady:.0}}}"));
        if [1, 10, 20, 30].contains(&n) {
            let _ = writeln!(
                table,
                "| {n} | {full:.0} ({dg}) | {steady:.0} | {:.1} |",
                steady * hz / 1000.0
            );
        }
    }
    let mut ch = String::from(BANNER);
    ch.push_str(SOURCE);
    ch.push_str("```vegalite\n{\n");
    ch.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    ch.push_str("  \"description\": \"Bytes per snapshot for one client by player count, full and steady state, against the 1,200-byte datagram\",\n");
    ch.push_str("  \"width\": \"container\",\n  \"height\": 240,\n");
    let _ = writeln!(ch, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    let _ = writeln!(
        ch,
        "  \"layer\": [\n    {{\"mark\": {{\"type\": \"line\", \"point\": true}}, \"encoding\": {{\"x\": {{\"field\": \"players\", \"type\": \"quantitative\", \"title\": \"Players (one vehicle each, all within 150 m)\"}}, \"y\": {{\"field\": \"bytes\", \"type\": \"quantitative\", \"title\": \"Bytes per snapshot, headers included\"}}, \"color\": {{\"field\": \"kind\", \"type\": \"nominal\", \"title\": \"Snapshot\"}}}}}},\n    {{\"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 4]}}, \"encoding\": {{\"y\": {{\"datum\": {}}}}}}}\n  ]",
        c.datagram_bytes
    );
    ch.push_str("}\n```\n");
    vec_files(ch, table)
}

fn vec_files(chart: String, table: String) -> GeneratedFile {
    // The chart and its table share one snippet.
    GeneratedFile {
        path: format!("{GENERATED_DIR}/net-bytes.md"),
        contents: format!("{chart}\n{}", table.trim_start_matches(BANNER).trim_start_matches(SOURCE)),
    }
}

/// The net protocol snippets.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/net.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let c = NetConfig::from_ron(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![render_quant(&c), render_chart(&c)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snippets_render_from_the_builtin_config() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = generate(&root).unwrap();
        assert!(files[0].contents.contains("smallest three"));
        assert!(files[1].contents.contains("vegalite"));
    }
}
