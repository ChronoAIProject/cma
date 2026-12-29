pub mod checked_build_revision {
    pub use crate::snapshot::{canonical_build_revision, valid_build_revision};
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

    pub open spec fn lower_hex(byte: u8) -> u8 {
        if 65 <= byte <= 70 { (byte + 32) as u8 } else { byte }
    }

    pub open spec fn canonical_revision_rule(bytes: Seq<u8>, revision: Option<Vec<u8>>) -> bool {
        &&& build_revision_rule(bytes, revision is Some)
        &&& revision is Some ==> {
            let output = revision->Some_0@;
            output =~= bytes.map(|_index: int, byte: u8| lower_hex(byte))
        }
    }

    }
}
