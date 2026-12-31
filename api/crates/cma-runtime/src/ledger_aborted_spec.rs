use crate::ledger_descriptor::descriptor_path_rule;

verus! {

pub open spec fn abandoned_stamp_rule(
    directory: bool, file: bool, links: u64, uid: u32, owner: u32,
    device: u64, inode: u64, mode: u32, length: u64, stamp: Option<Stamp>,
) -> bool {
    &&& (stamp.is_some() <==> uid == owner && (directory || file && links == 1))
    &&& (stamp.is_some() ==> {
        let entry = stamp.unwrap();
        &&& (entry.device, entry.inode, entry.mode) == (device, inode, mode)
        &&& entry.directory == directory
        &&& (directory ==> entry.size == 0)
        &&& (!directory ==> entry.size == length)
    })
}

pub open spec fn unpublished_file_rule(
    file: bool, links: u64, uid: u32, owner: u32, mode: u32, length: u64, limit: u64,
    valid: bool,
) -> bool {
    &&& (valid ==> file && links == 1 && uid == owner)
    &&& (valid ==> mode & 0o077 == 0 && length <= limit)
    &&& (file && links == 1 && uid == owner && mode & 0o077 == 0 && length <= limit ==> valid)
}

pub open spec fn unpublished_stage_rule(directory: bool, mode: u32) -> bool {
    directory && mode & 0o077 == 0
}

pub open spec fn reserve_prefix_rule(
    total: u64, limit: u64, chunk: Seq<u8>, next: Option<u64>,
) -> bool {
    let new_total = total as int + chunk.len();
    &&& (next.is_some() <==> new_total <= limit
        && (forall |i: int| 0 <= i < chunk.len() ==> #[trigger] chunk[i] == 0xa5))
    &&& (next.is_some() ==> next.unwrap() == new_total)
}

pub open spec fn conversion_stage_entry_rule(
    identity: &Stamp, path: Seq<PathPart<'_>>, stage: Seq<PathPart<'_>>, valid: bool,
) -> bool {
    let at_root = descriptor_path_rule(path, stage);
    &&& (valid ==> identity.mode & 0o077 == 0)
    &&& (valid && at_root ==> identity.directory)
    &&& (valid && !at_root ==> !identity.directory)
    &&& (identity.mode & 0o077 == 0 && (identity.directory <==> at_root) ==> valid)
}

pub open spec fn verified_inventory_entry(
    observed: (Vec<PathPart<'_>>, &Stamp), original: (Vec<PathPart<'_>>, &Stamp),
) -> bool {
    &&& descriptor_path_rule(observed.0@, original.0@)
    &&& (observed.1.device, observed.1.inode, observed.1.mode, observed.1.size, observed.1.directory)
        == (original.1.device, original.1.inode, original.1.mode, original.1.size, original.1.directory)
}

pub open spec fn unpublished_inventory_rule(
    observed: Seq<(Vec<PathPart<'_>>, &Stamp)>, original: Seq<(Vec<PathPart<'_>>, &Stamp)>, same: bool,
) -> bool {
    same <==> (observed.len() == original.len()
        && (forall |i: int| 0 <= i < observed.len() ==> verified_inventory_entry(
            #[trigger] observed[i], #[trigger] original[i],
        )))
}

pub open spec fn unpublished_database_rule<Path>(
    observed: Option<&Stamp>, stage: Path, proof: UnpublishedDatabase<Path>,
) -> bool {
    let nonempty = observed.is_some() && observed.unwrap().size != 0;
    &&& (proof is InspectClosed <==> nonempty)
    &&& (proof is InspectClosed ==> proof == UnpublishedDatabase::InspectClosed(stage))
}

pub open spec fn unpublished_barrier_rule<Path, Descriptor>(
    observed: bool, path: Path, descriptor: Option<Descriptor>,
    action: UnpublishedBarrier<Path, Descriptor>,
) -> bool {
    &&& (action is Absent <==> !observed)
    &&& (action is Hold <==> observed && descriptor.is_none())
    &&& (action is Verify ==> action == UnpublishedBarrier::Verify(path, descriptor.unwrap()))
}

pub open spec fn unpublished_removal_order_rule<Path>(
    markers: [Path; 5], database: Path, reserve: Path, writer: Path, paths: [Path; 8],
) -> bool {
    &&& (forall |index: int| 0 <= index < 5 ==> #[trigger] paths@[index] == markers@[index])
    &&& (paths@[5], paths@[6], paths@[7]) == (database, reserve, writer)
}

}
