use cma_runtime::attachment_rules::*;

#[test]
fn attachment_cleanup_contract() {
    assert_eq!(
        attachment_cleanup((1, 9), (1, 9), "upload.txt"),
        Some(["upload.txt", ".cma-upload.json"])
    );
    assert_eq!(attachment_cleanup((2, 9), (1, 9), "upload.txt"), None);
    assert_eq!(attachment_cleanup((1, 10), (1, 9), "upload.txt"), None);
}

#[test]
fn attachment_regular_contract() {
    assert!(attachment_regular(true, 1));
    assert!(!attachment_regular(false, 1));
    assert!(!attachment_regular(true, 2));
    assert!(!attachment_regular(true, 0));
}

#[test]
fn attachment_length_contract() {
    assert!(attachment_length_matches(7, 7));
    assert!(!attachment_length_matches(6, 7));
    assert!(!attachment_length_matches(8, 7));
}

#[test]
fn attachment_chunk_contract() {
    assert_eq!(attachment_chunk(8, 0), AttachmentChunk::End);
    assert_eq!(
        attachment_chunk(8, 7),
        AttachmentChunk::Read { remaining: 1 }
    );
    assert_eq!(
        attachment_chunk(8, 8),
        AttachmentChunk::Read { remaining: 0 }
    );
    assert_eq!(attachment_chunk(8, 9), AttachmentChunk::TooLong);
    assert_eq!(attachment_chunk(0, 0), AttachmentChunk::End);
    assert_eq!(attachment_chunk(0, 1), AttachmentChunk::TooLong);
}

#[test]
fn attachment_size_complete_contract() {
    assert!(attachment_size_complete(0));
    assert!(!attachment_size_complete(1));
}

#[test]
fn attachment_digest_contract() {
    assert!(attachment_digest_matches("0a", "0a"));
    assert!(!attachment_digest_matches("0a", "0A"));
    assert!(!attachment_digest_matches("0a", "0"));
}

#[test]
fn attachment_staging_range_contract() {
    assert_eq!(attachment_staging_range(64), Some(128));
    assert_eq!(attachment_staging_range(usize::MAX - 64), Some(usize::MAX));
    assert_eq!(attachment_staging_range(usize::MAX - 63), None);
}

#[test]
fn attachment_staging_suffix_contract() {
    assert_eq!(attachment_staging_suffix(0), None);
    assert_eq!(attachment_staging_suffix(1), Some(1));
    assert_eq!(attachment_staging_suffix(usize::MAX), Some(usize::MAX));
}

#[test]
fn attachment_mount_point_contract() {
    assert!(attachment_mount_point(Some("/home")));
    assert!(!attachment_mount_point(Some("/home/cma")));
    assert!(!attachment_mount_point(Some("/home/")));
    assert!(!attachment_mount_point(None));
}

#[test]
fn attachment_fs_status_contract() {
    assert!(attachment_fs_success(0));
    assert!(!attachment_fs_success(-1));
    assert!(!attachment_fs_success(1));
}

#[test]
fn attachment_publication_contract() {
    assert_eq!(attachment_publication::<u64>(Ok(()), 17, 39), AttachmentPublication::SyncAndRead);
    assert_eq!(attachment_publication(Err((Some(17), 5)), 17, 39), AttachmentPublication::ReadConcurrent);
    assert_eq!(attachment_publication(Err((Some(39), 5)), 17, 39), AttachmentPublication::ReadConcurrent);
    assert_eq!(attachment_publication(Err((None, 5)), 17, 39), AttachmentPublication::Refuse(5));
}

#[test]
fn attachment_directory_contract() {
    assert_eq!(attachment_existing_directory(Ok(17), 2), AttachmentDirectory::Open(17));
    assert_eq!(attachment_existing_directory::<u64>(Err(2), 2), AttachmentDirectory::Absent);
    assert_eq!(attachment_existing_directory::<u64>(Err(3), 2), AttachmentDirectory::Refuse);
}

#[test]
fn attachment_stage_attempt_contract() {
    assert_eq!(attachment_stage_attempt::<u64, u64>(Ok(17), 2), AttachmentStagingAttempt::Use(17));
    assert_eq!(attachment_stage_attempt::<u64, u64>(Err((2, 7)), 2), AttachmentStagingAttempt::Continue);
    assert_eq!(attachment_stage_attempt::<u64, u64>(Err((3, 7)), 2), AttachmentStagingAttempt::Refuse(7));
}

#[test]
fn attachment_open_flags_contract() {
    assert_eq!(attachment_open_flags(0b001, 0b010, 0b100), 0b111);
    assert_eq!(attachment_open_flags(0b010, 0b010, 0b100), 0b110);
}

#[test]
fn attachment_open_descriptor_contract() {
    assert_eq!(attachment_open_descriptor(-1), None);
    assert_eq!(attachment_open_descriptor(0), Some(0));
    assert_eq!(attachment_open_descriptor(19), Some(19));
}
