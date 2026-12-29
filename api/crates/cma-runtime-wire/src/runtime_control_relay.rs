//! Fixed non-writing stdio-to-loopback transport used to reach a runtime.
//! Its isolated interpreter and exact script bytes are also writer-fence evidence.

use sha2::{Digest as _, Sha256};

pub const PROGRAM: &str = "/usr/bin/python3";
pub const NATIVE_PROGRAM: &str = "/usr/local/bin/layer4-runtime";
pub const RELAY_FLAG: &str = "--relay";
pub const RUNTIME_PORT_STR: &str = "9090";
/// formal: no decision — Return the fixed supervisor program, relay flag and port in their command order.
pub fn native_command() -> [&'static str; 3] {
    [NATIVE_PROGRAM, RELAY_FLAG, RUNTIME_PORT_STR]
}

pub const SCRIPT: &str = include_str!("runtime_control_relay.py");
// Retained previous relay script digests for rolling upgrades across replicas.
const RETAINED_SCRIPT_SHA256: [[u8; 32]; 2] = [
    [
        0x50, 0xb1, 0xc2, 0x36, 0x01, 0x00, 0x50, 0xec, 0x95, 0x7e, 0xce, 0xc7, 0xce, 0x6b, 0x52,
        0xcc, 0x79, 0xed, 0xb5, 0x8e, 0x2e, 0xaa, 0xfe, 0xfd, 0x3d, 0xa7, 0xb9, 0x04, 0x3b, 0x21,
        0x30, 0x32,
    ],
    [
        0xe5, 0x95, 0x83, 0x5b, 0x63, 0x14, 0xff, 0x07, 0x70, 0xfd, 0xf9, 0x78, 0x17, 0xd6, 0x92,
        0x02, 0x95, 0xea, 0x38, 0x4a, 0x5a, 0xc3, 0xbf, 0xdd, 0x04, 0x76, 0xb9, 0x0c, 0x81, 0xb7,
        0x9a, 0x4f,
    ],
];

// formal: no decision — Return the fixed interpreter, flags and relay source in argument order.
pub fn command() -> [&'static str; 5] {
    [PROGRAM, "-I", "-u", "-c", SCRIPT]
}

// formal: blocked — Recognize exact NUL-terminated native and legacy relay argument vectors. | process command encoding | Argument framing and comparison with retained script digests are unproved.
pub fn matches_command_line(bytes: &[u8]) -> bool {
    let Some(body) = bytes.strip_suffix(&[0]) else {
        return false;
    };
    let mut parts = body.split(|byte| *byte == 0);
    let Some(first) = parts.next() else {
        return false;
    };
    if first == NATIVE_PROGRAM.as_bytes() {
        return parts.next() == Some(RELAY_FLAG.as_bytes())
            && parts.next() == Some(RUNTIME_PORT_STR.as_bytes())
            && parts.next().is_none();
    }
    if first != PROGRAM.as_bytes() {
        return false;
    }
    let prefix_matches = ["-I", "-u", "-c"]
        .into_iter()
        .all(|expected| parts.next() == Some(expected.as_bytes()));
    if !prefix_matches {
        return false;
    }
    let Some(script) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    if script == SCRIPT.as_bytes() {
        return true;
    }
    let digest: [u8; 32] = Sha256::digest(script).into();
    RETAINED_SCRIPT_SHA256.contains(&digest)
}
