pub mod checked_build_revision {
    pub use crate::snapshot::valid_build_revision;
    use vstd::prelude::*;

    verus! {

    pub open spec fn revision_hex_byte(byte: u8) -> bool {
        (48 <= byte <= 57) || (65 <= byte <= 70) || (97 <= byte <= 102)
    }

    pub open spec fn build_revision_rule(bytes: Seq<u8>, accepted: bool) -> bool {
        let full_length = bytes.len() == 40 || bytes.len() == 64;
        let all_hex = forall |index: int| 0 <= index < bytes.len()
            ==> revision_hex_byte(#[trigger] bytes[index]);
        accepted == (full_length && all_hex)
    }

    }
}
