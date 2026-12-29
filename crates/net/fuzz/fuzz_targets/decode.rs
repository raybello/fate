//! Every fate-net decoder on arbitrary bytes: none may panic.
#![no_main]

use fate_net::NetConfig;
use fate_net::bits::BitReader;
use fate_net::events::decode_event;
use fate_net::messages::{DatagramHeader, Input, NetMessage, OwnVehicleState, Ping, TimeSync};
use fate_net::session::{ClientConn, ServerConn};
use fate_net::snapshot::Snapshot;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let cfg = NetConfig::builtin();
    let _ = DatagramHeader::read(data);
    let _ = ClientConn::new(&cfg).receive(data, &cfg);
    let _ = ServerConn::new(&cfg).receive(data, &cfg);
    let _ = decode_event(data);
    let _ = Snapshot::read(&mut BitReader::new(data), None, &cfg);
    let _ = Input::read(&mut BitReader::new(data), None, &cfg);
    let _ = Ping::read(&mut BitReader::new(data), None, &cfg);
    let _ = TimeSync::read(&mut BitReader::new(data), None, &cfg);
    let _ = OwnVehicleState::read(&mut BitReader::new(data), None, &cfg);
});
