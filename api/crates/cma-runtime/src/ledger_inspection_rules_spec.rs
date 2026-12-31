verus! {

pub open spec fn database_stamp_rule(observed: &DatabaseStamp, original: &DatabaseStamp) -> bool {
    (observed.length, observed.modified, observed.changed)
        == (original.length, original.modified, original.changed)
}

pub open spec fn closed_copy_length_rule(copied: u64, stamp: &DatabaseStamp) -> bool {
    copied == stamp.length
}

pub open spec fn copy_reserve_rule(remaining: u64) -> bool {
    !(0 < remaining)
}

pub open spec fn closed_inspection_limits_rule(mode: InspectionMode, plan: (u64, bool)) -> bool {
    &&& (plan.1 <==> mode is Fresh)
    &&& match mode {
        InspectionMode::Fresh => plan.0 == 524_288,
        InspectionMode::Retained(pages) => plan.0 == pages as int * 4096,
    }
}

pub open spec fn closed_inspection_metadata_rule(
    slot: usize, directory: bool, file: bool, links: u64, mode: u32, uid: u32, owner: u32,
    refused: Option<InspectionMetadataHold>,
) -> bool {
    let root = slot == 0;
    let kind = (root && directory) || (!root && file);
    let link = root || links == 1;
    let private = mode & 0o077 == 0;
    &&& (refused == Some(InspectionMetadataHold::Directory) <==> root && !directory)
    &&& (refused == Some(InspectionMetadataHold::File) <==> !root && !file)
    &&& (refused == Some(InspectionMetadataHold::LinkCount) <==> kind && !link)
    &&& (refused == Some(InspectionMetadataHold::Mode) <==> kind && link && !private)
    &&& (refused == Some(InspectionMetadataHold::Owner) <==> kind && link && private && uid != owner)
    &&& (refused.is_none() <==> kind && link && private && uid == owner)
}

pub open spec fn closed_database_identity_rule(
    original: [(u64, u64); 3], observed: (u64, u64), stamp: &DatabaseStamp, maximum: u64,
) -> bool {
    original@[1] == observed && stamp.length <= maximum
}

}
