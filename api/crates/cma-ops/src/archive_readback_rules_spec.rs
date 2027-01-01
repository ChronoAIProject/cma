verus! {

pub open spec fn archive_manifest_header_rule(format: u32, operation: &str, expected: &str, valid: bool) -> bool {
    valid == (format == 1 && operation@ == expected@)
}

pub open spec fn archive_digest_agrees_rule(actual: &str, expected: &str, same: bool) -> bool {
    same == (actual@ == expected@)
}

pub open spec fn archive_original_bytes_rule(actual: Seq<u8>, expected: Seq<u8>, same: bool) -> bool {
    same == (actual =~= expected)
}

pub open spec fn archive_file_contents_rule(
    regular: bool,
    objects: usize,
    length: u64,
    contents: Option<ArchiveFileContents>,
) -> bool {
    match contents {
        Some(ArchiveFileContents::Regular { length: kept }) => regular && kept == length,
        Some(ArchiveFileContents::NonFile) => !regular && objects == 0,
        None => !regular && objects > 0,
    }
}

pub open spec fn archive_file_rebuilt_rule(
    contents: &ArchiveFileContents,
    bytes: u64,
    actual: &str,
    expected: &str,
    valid: bool,
) -> bool {
    valid == (actual@ == expected@ && match contents {
        ArchiveFileContents::Regular { length } => bytes == *length,
        ArchiveFileContents::NonFile => true,
    })
}

pub open spec fn archive_reconstruction_size_rule(actual: u64, expected: u64, valid: bool) -> bool {
    valid == (actual == expected)
}

pub open spec fn archive_database_extent_rule(
    documents: u64,
    expected_documents: u64,
    bytes: u64,
    expected_bytes: u64,
    valid: bool,
) -> bool {
    valid == (documents == expected_documents && bytes == expected_bytes)
}

pub open spec fn archive_role_has_records_rule(records: usize, valid: bool) -> bool {
    valid == (records > 0)
}

pub open spec fn archive_role_retained_rule(roles: Seq<&str>, role: &str, valid: bool) -> bool {
    valid == (exists|i: int| 0 <= i < roles.len() && #[trigger] roles[i]@ == role@)
}

pub open spec fn archive_bson_width(width: Option<i32>) -> Option<int> {
    match width {
        None => Some(4int),
        Some(width) if width >= 5 => Some(width as int),
        Some(_) => None,
    }
}

pub open spec fn archive_bson_extent_rule(data: usize, offset: usize, width: Option<i32>, end: Option<usize>) -> bool {
    match end {
        Some(end) => archive_bson_width(width) matches Some(width)
            && end as int == offset as int + width && end <= data,
        None => !(archive_bson_width(width) matches Some(width) && offset as int + width <= data as int),
    }
}

pub open spec fn archive_bson_record_rule(unique: bool, documents: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => unique && next as int == documents as int + 1,
        None => !unique || documents == u64::MAX,
    }
}


pub open spec fn archive_policy_agrees_rule(
    expected: ArchivePolicy<'_>,
    observed: ArchivePolicy<'_>,
    accepted: bool,
) -> bool {
    accepted == (
        expected.format == observed.format
        && expected.bucket@ == observed.bucket@
        && expected.metageneration@ == observed.metageneration@
        && expected.permanent_hold == observed.permanent_hold
        && expected.private_uniform_access == observed.private_uniform_access
        && expected.independent_read_only == observed.independent_read_only
    )
}

pub open spec fn archive_private_output_rule(mode: u32) -> bool {
    mode == 0o600
}
}
