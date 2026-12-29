#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_spec.rs");

// Rule — Recognize only the seven ASCII letters of running with either case at each position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == runtime_state_is_running(bytes@)))]
pub fn is_running(bytes: &[u8]) -> bool {
    let expected = [b'r', b'u', b'n', b'n', b'i', b'n', b'g'];
    if bytes.len() != expected.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() == expected.len(),
            expected@ =~= seq![b'r', b'u', b'n', b'n', b'i', b'n', b'g'],
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> {
                let byte = #[trigger] bytes@[i];
                byte == expected@[i] || byte as int + 32 == expected@[i] as int
            },
        decreases bytes.len() - index
    ))]
    for index in 0..bytes.len() {
        let byte = bytes[index];
        let lowercase = expected[index];
        if byte != lowercase && u16::from(byte) + 32 != u16::from(lowercase) {
            return false;
        }
    }
    true
}
