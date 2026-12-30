verus! {

pub open spec fn archive_file_mode_rule(mode: u32, accepted: bool) -> bool {
    accepted == (mode & 63 == 0)
}

pub open spec fn archive_owner_size_rule(
    uid: u32, effective_uid: u32, size: u64, limit: u64, accepted: bool,
) -> bool {
    accepted == (uid == effective_uid && size <= limit)
}

pub open spec fn archive_publication_parent_rule(
    uid: u32, effective_uid: u32, mode: u32, accepted: bool,
) -> bool {
    accepted == (uid == effective_uid && mode & 18 == 0)
}

}
