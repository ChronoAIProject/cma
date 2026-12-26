verus! {
// Operation key grammar from valid_idempotency_key: 1 to 255 visible ASCII bytes.
pub open spec fn visible_key(bytes: &[u8]) -> bool {
    &&& 1 <= bytes@.len() <= 255
    &&& forall |i: int| 0 <= i < bytes@.len() ==> 33 <= #[trigger] bytes@[i] <= 126
}

// Visible ASCII excludes space, DEL and the control bytes.
pub open spec fn visible_byte(byte: u8, accepted: bool) -> bool {
    accepted == (33 <= byte <= 126)
}
}
