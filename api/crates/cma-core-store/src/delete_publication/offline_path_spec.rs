verus! {

pub open spec fn offline_delete_slot_rule(slot: Seq<u8>, valid: bool) -> bool {
    valid == (
        slot.len() > 0
        && (slot.len() != 1 || slot[0] != b'.')
        && (slot.len() != 2 || slot[0] != b'.' || slot[1] != b'.')
        && (forall |i: int| 0 <= i < slot.len() ==> slot[i] != b'/')
    )
}

}
