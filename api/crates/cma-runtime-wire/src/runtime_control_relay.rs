//! Fixed non-writing stdio-to-loopback transport used to reach a runtime.
//! Its isolated interpreter and exact script bytes are also writer-fence evidence.

use sha2::{Digest as _, Sha256};

mod relay_rules;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_control_relay_exports_spec.rs");

pub const PROGRAM: &str = "/usr/bin/python3";
pub const NATIVE_PROGRAM: &str = "/usr/local/bin/layer4-runtime";
pub const RELAY_FLAG: &str = "--relay";
pub const RUNTIME_PORT_STR: &str = "9090";
/// formal: no decision — Return the fixed supervisor program, relay flag and port in their command order.
pub fn native_command() -> [&'static str; 3] {
    [NATIVE_PROGRAM, RELAY_FLAG, RUNTIME_PORT_STR]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SCRIPT: &str = include_str!("runtime_control_relay.py");
// formal: no decision — Return the fixed interpreter, flags and relay source in argument order.
pub fn command() -> [&'static str; 5] {
    [PROGRAM, "-I", "-u", "-c", SCRIPT]
}

// formal: core — Run the exact relay command rule with the SHA-256 library. | SHA-256 | The library hashes the argument selected by the checked rule. | runtime_control_relay::relay_rules::relay_matches_with
pub fn matches_command_line(bytes: &[u8]) -> bool {
    relay_rules::relay_matches_with(bytes, |script| Sha256::digest(script).into())
}
