use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn ledger_hex_rule(bytes: Seq<u8>, size: usize) -> bool {
    bytes.len() == size
        && forall |i: int| 0 <= i < bytes.len() ==>
            48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102
}

}
