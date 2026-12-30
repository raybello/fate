//! FATE-57 acceptance (determinism): the client simulating its own inputs
//! and the server simulating them as they arrived through the protocol
//! (fate-net `Input` packets of 8 frames over `sim_link` at 100 ms ± 20 ms,
//! 2 % loss) end 600 ticks in the same state, bit for bit.

use fate_core::InputFrame;
use fate_game::sim_host::SimHost;
use fate_net::NetConfig;
use fate_net::messages::Input;
use fate_net::predict::TICK_US;
use fate_net::session::{ClientConn, ServerConn};
use fate_net::sim_link::{LinkConfig, SimLink};

#[test]
fn client_and_server_agree_after_600_ticks() {
    let cfg = NetConfig::builtin();
    let mut client_sim = SimHost::new("test.longdrive", 3).expect("scenario");
    let mut server_sim = SimHost::new("test.longdrive", 3).expect("scenario");
    let mut client = ClientConn::new(&cfg);
    let mut server = ServerConn::new(&cfg);
    let mut up = SimLink::new(LinkConfig::CI, 9);
    // Inputs go out 10 ticks (167 ms) ahead of the server's tick: more than
    // the worst one-way time of 120 ms.
    let lead = 10u32;
    let mut frames: Vec<InputFrame> = Vec::new();
    let mut sent = 0u32;
    let mut now = 0u64;
    while server_sim.tick().0 < 600 {
        now += 500;
        // The client produces its input for tick `sent` once the clock says
        // so, simulates it, and sends the last 8.
        while sent < 600 && (now as f64) >= (f64::from(sent) - f64::from(lead)) * TICK_US {
            let f = client_sim.scripted_inputs()[0];
            client_sim.step(vec![f]);
            frames.push(f);
            let from = frames.len().saturating_sub(8);
            let m = Input {
                view_tick: None,
                first_tick: from as u32,
                frames: frames[from..].to_vec(),
            };
            up.send(now, &client.write_input(&m, &cfg));
            sent += 1;
        }
        while let Some(d) = up.poll(now) {
            server.receive(&d, &cfg).expect("input decodes");
        }
        // The server ticks on its own clock, on what has arrived.
        let t = server_sim.tick().0;
        if (now as f64) >= f64::from(t + 1) * TICK_US {
            let f = server.inputs.take(t);
            server_sim.step(vec![f]);
        }
    }
    assert_eq!(
        server.inputs.missing, 0,
        "every input arrived before its tick"
    );
    assert!(up.lost > 0, "the link lost packets: {}", up.lost);
    assert_eq!(client_sim.tick().0, 600);
    assert_eq!(
        client_sim.hash(),
        server_sim.hash(),
        "the states after 600 ticks"
    );
}
