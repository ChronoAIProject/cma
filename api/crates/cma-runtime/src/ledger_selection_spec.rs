use crate::enforcement::same_bytes;

verus! {

pub open spec fn guard_writer_rule(observed: [(u64, u64); 3], held: (u64, u64)) -> bool {
    observed@[2] == held
}

pub open spec fn guard_inode_set_rule(observed: [(u64, u64); 3], original: [(u64, u64); 3]) -> bool {
    forall |i: int| 0 <= i < 3 ==> #[trigger] observed@[i] == original@[i]
}

pub open spec fn guard_opening_rule(
    store: Option<&[u8]>, original: &[u8], previous: u64, born: u64,
    configured: u64, action: GuardOpening,
) -> bool {
    let recognized = store.is_some() && same_bytes(store.unwrap()@, original@) && born <= previous <= configured;
    &&& (action is Hold <==> !recognized)
    &&& (action is VerifyExisting <==> recognized && previous == configured)
    &&& (action is PublishSuccessor <==> recognized && previous < configured)
}


pub open spec fn guard_path_metadata_rule(
    slot: usize, is_directory: bool, is_file: bool, links: u64,
) -> bool {
    (slot == 0 && is_directory) || (slot != 0 && is_file && links == 1)
}
}
