//! Ownership and bounds for retaining an attachment on the Home volume.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Stable identity as observed through a directory descriptor or its name.
pub type AttachmentInode = (u64, u64);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ATTACHMENT_RECORD: &str = ".cma-upload.json";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STAGING_PROBES: usize = 64;

#[cfg_attr(verus_keep_ghost, verus_spec(targets => ensures attachment_cleanup_rule(named, owned, payload, targets)))]
pub fn attachment_cleanup(
    named: AttachmentInode,
    owned: AttachmentInode,
    payload: &str,
) -> Option<[&str; 2]> {
    if named.0 == owned.0 && named.1 == owned.1 {
        Some([payload, ATTACHMENT_RECORD])
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures attachment_regular_rule(regular, links, accepted)))]
pub fn attachment_regular(regular: bool, links: u64) -> bool {
    regular && links == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures attachment_length_rule(observed, expected, accepted)))]
pub fn attachment_length_matches(observed: u64, expected: u64) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentChunk {
    End,
    Read { remaining: u64 },
    TooLong,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures attachment_chunk_rule(remaining, read, action)))]
pub fn attachment_chunk(remaining: u64, read: u64) -> AttachmentChunk {
    if read == 0 {
        AttachmentChunk::End
    } else if read > remaining {
        AttachmentChunk::TooLong
    } else {
        AttachmentChunk::Read {
            remaining: remaining - read,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures attachment_size_complete_rule(remaining, complete)))]
pub fn attachment_size_complete(remaining: u64) -> bool {
    remaining == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures attachment_digest_rule(computed, requested, matched)))]
pub fn attachment_digest_matches(computed: &str, requested: &str) -> bool {
    computed == requested
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures attachment_staging_range_rule(start, next)))]
pub fn attachment_staging_range(start: usize) -> Option<usize> {
    start.checked_add(STAGING_PROBES)
}

#[cfg_attr(verus_keep_ghost, verus_spec(suffix => ensures attachment_staging_suffix_rule(attempt, suffix)))]
pub fn attachment_staging_suffix(attempt: usize) -> Option<usize> {
    if attempt == 0 {
        None
    } else {
        Some(attempt)
    }
}

/// Metadata parsers supply the fifth mountinfo field, when present.
#[cfg_attr(verus_keep_ghost, verus_spec(mounted => ensures attachment_mount_point_rule(mount_point, mounted)))]
pub fn attachment_mount_point(mount_point: Option<&str>) -> bool {
    match mount_point {
        Some(path) => path == "/home",
        None => false,
    }
}

/// POSIX mkdirat and renameat, and Linux renameat2(2), return zero on success.
#[cfg_attr(verus_keep_ghost, verus_spec(committed => ensures attachment_fs_status_rule(status, committed)))]
pub fn attachment_fs_success(status: i64) -> bool {
    status == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentPublication<E> {
    SyncAndRead,
    ReadConcurrent,
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attachment_publication_rule(observed, occupied, nonempty, step)))]
pub fn attachment_publication<E>(
    observed: Result<(), (Option<i32>, E)>,
    occupied: i32,
    nonempty: i32,
) -> AttachmentPublication<E> {
    match observed {
        Ok(()) => AttachmentPublication::SyncAndRead,
        Err((code, _)) if code == Some(occupied) || code == Some(nonempty) => {
            AttachmentPublication::ReadConcurrent
        }
        Err((_, error)) => AttachmentPublication::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentDirectory<T> {
    Open(T),
    Absent,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attachment_directory_rule(observed, missing, step)))]
pub fn attachment_existing_directory<T>(
    observed: Result<T, u32>,
    missing: u32,
) -> AttachmentDirectory<T> {
    match observed {
        Ok(directory) => AttachmentDirectory::Open(directory),
        Err(kind) if kind == missing => AttachmentDirectory::Absent,
        Err(_) => AttachmentDirectory::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentStagingAttempt<T, E> {
    Use(T),
    Continue,
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attachment_stage_attempt_rule(observed, occupied, step)))]
pub fn attachment_stage_attempt<T, E>(
    observed: Result<T, (u32, E)>,
    occupied: u32,
) -> AttachmentStagingAttempt<T, E> {
    match observed {
        Ok(stage) => AttachmentStagingAttempt::Use(stage),
        Err((kind, _)) if kind == occupied => AttachmentStagingAttempt::Continue,
        Err((_, error)) => AttachmentStagingAttempt::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures attachment_open_flags_rule(requested, no_follow, close_on_exec, flags)))]
pub fn attachment_open_flags(requested: i32, no_follow: i32, close_on_exec: i32) -> i32 {
    let flags = requested | no_follow | close_on_exec;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((requested | no_follow) | close_on_exec == requested | (no_follow | close_on_exec))
            by (bit_vector);
    }
    flags
}

#[cfg_attr(verus_keep_ghost, verus_spec(descriptor => ensures attachment_open_descriptor_rule(raw, descriptor)))]
pub fn attachment_open_descriptor(raw: i32) -> Option<i32> {
    if raw == -1 {
        None
    } else {
        Some(raw)
    }
}
