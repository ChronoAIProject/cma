verus! {

pub open spec fn attachment_cleanup_rule(
    named: AttachmentInode, owned: AttachmentInode, payload: &str, targets: Option<[&str; 2]>,
) -> bool {
    &&& (targets is Some) <==> named == owned
    &&& targets matches Some(names) ==> names@[0]@ == payload@ && names@[1]@ == ".cma-upload.json"@
}

pub open spec fn attachment_regular_rule(regular: bool, links: u64, accepted: bool) -> bool {
    accepted <==> (regular && links == 1)
}

pub open spec fn attachment_length_rule(observed: u64, expected: u64, accepted: bool) -> bool {
    accepted <==> observed as int - expected as int == 0
}

pub open spec fn attachment_chunk_rule(remaining: u64, read: u64, action: AttachmentChunk) -> bool {
    &&& (action is End) <==> read == 0
    &&& (action is TooLong) <==> read > remaining
    &&& action matches AttachmentChunk::Read { remaining: left } ==> read > 0 && left + read == remaining
}

pub open spec fn attachment_size_complete_rule(remaining: u64, complete: bool) -> bool {
    complete <==> !(remaining > 0)
}

pub open spec fn attachment_digest_rule(computed: &str, requested: &str, matched: bool) -> bool {
    matched <==> computed@ == requested@
}

pub open spec fn attachment_staging_range_rule(start: usize, next: Option<usize>) -> bool {
    &&& (next is Some) <==> start + 64 <= usize::MAX
    &&& next matches Some(end) ==> (end - start) == 64
}

pub open spec fn attachment_staging_suffix_rule(attempt: usize, suffix: Option<usize>) -> bool {
    &&& (suffix is None) <==> attempt == 0
    &&& suffix matches Some(index) ==> index == attempt
}

pub open spec fn attachment_mount_point_rule(mount_point: Option<&str>, mounted: bool) -> bool {
    mounted <==> (mount_point matches Some(path) && path@ == "/home"@)
}

pub open spec fn attachment_fs_status_rule(status: i64, committed: bool) -> bool {
    committed <==> (-1 < status < 1)
}

}
