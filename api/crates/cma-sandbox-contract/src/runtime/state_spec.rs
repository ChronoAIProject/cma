verus! {

// ASCII case-folding preserves every letter's order and the exact length.
pub open spec fn runtime_state_is_running(bytes: Seq<u8>) -> bool {
    let expected = seq![b'r', b'u', b'n', b'n', b'i', b'n', b'g'];
    &&& bytes.len() == expected.len()
    &&& forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        let lowercase = expected[i];
        byte == lowercase || byte as int + 32 == lowercase as int
    }
}

}
