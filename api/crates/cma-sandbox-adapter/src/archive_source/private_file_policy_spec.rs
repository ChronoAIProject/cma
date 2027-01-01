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

pub open spec fn archive_evidence_matches_rule(existing: Seq<u8>, proposed: Seq<u8>, matches: bool) -> bool {
    matches == (existing == proposed)
}

pub open spec fn archive_private_read_bound_rule(observed: usize, limit: usize, result: bool) -> bool {
    result == (observed <= limit)
}

pub open spec fn archive_private_probe_length_rule(limit: u64, probe: Option<u64>) -> bool {
    match probe {
        Some(length) => length as int == limit as int + 1,
        None => limit == u64::MAX,
    }
}

pub open spec fn archive_private_file_allowed_rule(mode: u32, uid: u32, effective_uid: u32, size: u64, limit: u64, allowed: bool) -> bool {
    allowed == (mode & 63 == 0 && uid == effective_uid && size <= limit)
}

}
