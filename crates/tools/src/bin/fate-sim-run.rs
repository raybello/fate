//! `fate-sim-run`: the headless simulation runner. Scenarios, replays and
//! reports arrive in FATE-16; for now it prints its version.

fn main() {
    println!("fate-sim-run ({})", fate_tools::version());
}
