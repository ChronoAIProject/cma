verus! {

pub open spec fn checkpoint_archive_sandbox_byte(byte: u8) -> bool {
    b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
        || byte == b'_' || byte == b'-'
}

pub open spec fn checkpoint_archive_sandbox_id_rule(id: Seq<u8>, valid: bool) -> bool {
    valid == (
        5 <= id.len() <= 128
        && id[0] == b's' && id[1] == b'b' && id[2] == b'x' && id[3] == b'_'
        && (forall |i: int| 4 <= i < id.len() ==> checkpoint_archive_sandbox_byte(#[trigger] id[i]))
    )
}

pub open spec fn checkpoint_archive_capture_rule(epoch: u64, fence: u64, valid: bool) -> bool {
    valid == (epoch > 0 && fence > 0)
}

pub open spec fn checkpoint_archive_reference_shape(reference: Seq<u8>) -> bool {
    reference.len() == 73
        && reference[0] == b'h' && reference[1] == b'o' && reference[2] == b'm'
        && reference[3] == b'e' && reference[4] == b'-'
        && reference[69] == b'.' && reference[70] == b'c'
        && reference[71] == b'm' && reference[72] == b'a'
        && crate::rules::lower_hex_rule(reference.subrange(5, 69), true)
}

pub open spec fn checkpoint_archive_reference_rule(
    reference: Seq<u8>, digest: Option<&[u8]>,
) -> bool {
    match digest {
        Some(bytes) => checkpoint_archive_reference_shape(reference) && bytes@ == reference.subrange(5, 69),
        None => !checkpoint_archive_reference_shape(reference),
    }
}

pub open spec fn checkpoint_archive_digest_size_rule(
    reference: Seq<u8>, expected: Seq<u8>, size: u64, limit: u64, valid: bool,
) -> bool {
    valid == (checkpoint_archive_reference_shape(reference)
        && reference.subrange(5, 69) =~= expected
        && 1 <= size <= limit)
}

pub open spec fn checkpoint_archive_manifest_identity_rule(
    version: i64, sandbox: Seq<u8>, id: Seq<u8>, valid: bool,
) -> bool {
    valid == (version == 1 && checkpoint_archive_sandbox_id_rule(sandbox, true)
        && crate::checkpoint_tombstone::checkpoint_tombstone_id_rule(id, true))
}

pub open spec fn checkpoint_archive_storage_key_rule(
    stored_key: &str, stored_id: &str, legacy_key: &str, versioned_key: &str,
    derived_id: Option<Option<&str>>, valid: bool,
) -> bool {
    valid == (
        (derived_id is None && (stored_key@ == legacy_key@ || stored_key@ == versioned_key@))
        || (derived_id is Some && derived_id->Some_0 is Some
            && derived_id->Some_0->Some_0@ == stored_id@ && stored_key@ == versioned_key@)
    )
}

pub open spec fn checkpoint_archive_lifecycle_rule(
    state: u8, confirmed: bool, cleanup_ms: i64, valid: bool,
) -> bool {
    valid == (cleanup_ms > 0 && (
        (state == 0 && !confirmed) || (state == 1 && confirmed) || state == 2
    ))
}

pub open spec fn checkpoint_archive_manifest_admission_rule(
    stage_valid: bool, state: u8, confirmed: bool, cleanup_ms: i64,
    reference: Seq<u8>, digest: Seq<u8>, size: i64, limit: u64, valid: bool,
) -> bool {
    valid <==> stage_valid
        && checkpoint_archive_lifecycle_rule(state, confirmed, cleanup_ms, true)
        && 0 <= size
        && checkpoint_archive_digest_size_rule(reference, digest, size as u64, limit, true)
}

pub open spec fn checkpoint_archive_object_key_rule(owner: &str, id: &str, key: Seq<char>) -> bool {
    key == "cma/checkpoints/"@ + owner@ + "/"@ + id@ + ".cma"@
}

pub open spec fn checkpoint_archive_lookup_rule(
    sandbox_id: &str, object_reference: &str, filter: CheckpointArchiveLookup<'_>,
) -> bool {
    filter.sandbox_id@ == sandbox_id@
        && filter.object_reference@ == object_reference@
        && filter.state@ == "published"@
}

}
