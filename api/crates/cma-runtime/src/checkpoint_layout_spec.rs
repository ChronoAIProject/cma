use crate::enforcement::checkpoint_payload_rule;

verus! {

pub open spec fn file_size(size: Option<u64>) -> int {
    match size { Some(bytes) => bytes as int, None => 0 }
}

pub open spec fn prefix_size(files: Seq<Option<u64>>, count: nat) -> int
    decreases count,
{
    if count == 0 { 0 } else {
        prefix_size(files, (count - 1) as nat) + file_size(files[(count - 1) as int])
    }
}

pub open spec fn file_offset_at(files: Seq<Option<u64>>, index: int, offset: Option<u64>) -> bool {
    match files[index] {
        None => offset is None,
        Some(_) => offset is Some && (offset->Some_0 as int) == prefix_size(files, index as nat),
    }
}

pub open spec fn checkpoint_layout_rule(
    files: Seq<Option<u64>>, limit: u64, result: &Result<Vec<Option<u64>>, PayloadRefusal>,
) -> bool {
    match *result {
        Ok(offsets) => {
            &&& offsets@.len() == files.len()
            &&& (forall|i: int| 0 <= i <= files.len() ==> #[trigger] prefix_size(files, i as nat) <= limit)
            &&& (forall|i: int| 0 <= i < files.len() && files[i] is None ==> (#[trigger] offsets@[i]) is None)
            &&& (forall|i: int| 0 <= i < files.len() && files[i] is Some ==> file_offset_at(files, i, #[trigger] offsets@[i]))
        }
        Err(reason) => exists|i: int| 0 <= i < files.len()
            && {
                &&& prefix_size(files, i as nat) <= limit
                &&& (forall|j: int| 0 <= j < i ==> #[trigger] prefix_size(files, j as nat) <= limit)
                &&& match reason {
                    PayloadRefusal::Overflow => #[trigger] prefix_size(files, (i + 1) as nat) > u64::MAX,
                    PayloadRefusal::Limit => limit < #[trigger] prefix_size(files, (i + 1) as nat) <= u64::MAX,
                }
            },
    }
}

pub open spec fn checkpoint_name_order_rule(left: Seq<u8>, right: Seq<u8>, ordered: bool) -> bool {
    let common = if left.len() < right.len() { left.len() } else { right.len() };
    let shorter_prefix = left.len() <= right.len()
        && (forall|i: int| 0 <= i < common ==> #[trigger] left[i] == right[i]);
    let smaller_differing_byte = exists|i: int| 0 <= i < common && #[trigger] left[i] < right[i]
        && (forall|j: int| 0 <= j < i ==> #[trigger] left[j] == right[j]);
    &&& (ordered && !(left.len() > right.len() && (forall|i: int| 0 <= i < common ==> #[trigger] left[i] == right[i]))
        ==> shorter_prefix || smaller_differing_byte)
    &&& (ordered && (forall|i: int| 0 <= i < common ==> #[trigger] left[i] == right[i]) ==> left.len() <= right.len())
    &&& (shorter_prefix || smaller_differing_byte ==> ordered)
}

pub open spec fn checkpoint_paths_order_rule(paths: Seq<&[u8]>, ordered: bool) -> bool {
    let in_order = forall|i: int| 1 <= i < paths.len()
        ==> checkpoint_name_order_rule(paths[i-1]@, (#[trigger] paths[i])@, true);
    &&& (ordered && paths.len() > 1 ==> in_order)
    &&& (in_order ==> ordered)
}

pub open spec fn checkpoint_manifest_payload_rule(offset: u64, length: u64, result: Result<u64, PayloadRefusal>) -> bool {
    checkpoint_payload_rule(offset, length, 17_179_869_184u64, result)
}

pub open spec fn manifest_file_size(entry: CheckpointLayoutEntry<'_>) -> Option<u64> {
    if entry.kind is File { Some(entry.size) } else { None }
}

pub open spec fn manifest_file_sizes(entries: Seq<CheckpointLayoutEntry<'_>>) -> Seq<Option<u64>> {
    Seq::new(entries.len(), |i: int| manifest_file_size(entries[i]))
}

pub open spec fn manifest_path_names(entries: Seq<CheckpointLayoutEntry<'_>>) -> Seq<&[u8]> {
    Seq::new(entries.len(), |i: int| entries[i].path)
}

pub open spec fn checkpoint_manifest_offsets_rule(
    entries: Seq<CheckpointLayoutEntry<'_>>, result: &Result<Vec<Option<u64>>, LayoutRefusal>,
) -> bool {
    let ordered = checkpoint_paths_order_rule(manifest_path_names(entries), true);
    let files = manifest_file_sizes(entries);
    let limit = 17_179_869_184u64;
    match *result {
        Err(LayoutRefusal::Unordered) => !ordered,
        Err(LayoutRefusal::Payload(error)) => ordered && checkpoint_layout_rule(files, limit, &Err(error)),
        Ok(offsets) => ordered && checkpoint_layout_rule(files, limit, &Ok(offsets)),
    }
}

}
