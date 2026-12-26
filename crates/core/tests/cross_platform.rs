//! Results that must be bit-identical on native and wasm32. CI runs this file
//! natively (`cargo test`) and in Node through wasm-bindgen-test
//! (`cargo test -p fate-core --target wasm32-unknown-unknown --test cross_platform`).

use fate_core::hash::state_hash;
use fate_core::rng::{self, Rng};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

/// First four outputs of `rng::stream(1, 2)`. If this changes, every replay
/// and world seed changes with it: that needs the owner's review.
const STREAM_1_2: [u64; 4] = [
    0x894b_0efc_a2bf_273d,
    0xeee6_653d_e7fd_f800,
    0x0933_bc0e_4635_7af1,
    0x9d4f_c57b_9c86_4a09,
];

#[test]
fn rng_stream_1_2_first_four() {
    let mut r = rng::stream(1, 2);
    let got: [u64; 4] = std::array::from_fn(|_| r.next_u64());
    assert_eq!(got, STREAM_1_2, "got {got:#018x?}");
}

#[test]
fn state_hash_is_stable() {
    assert_eq!(state_hash(b"fate"), 0x5f6d_97d8_5977_f6c4);
}
