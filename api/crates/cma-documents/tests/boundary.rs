use cma_documents::document_artifacts::{
    DocumentAccess, DocumentError::*, DocumentPermission::*, DocumentQuotaRefusal,
};
use cma_documents::rules::*;

#[test]
fn access_boundary() {
    assert_eq!(
        access(true, Some(Read), Some(Comment)),
        Ok(DocumentAccess::Owner)
    );
    assert_eq!(access(false, None, None), Err(NotFound));
    assert_eq!(access(false, Some(Read), None), Ok(DocumentAccess::Read));
    assert_eq!(access(false, None, Some(Read)), Ok(DocumentAccess::Read));
    assert_eq!(
        access(false, Some(Read), Some(Comment)),
        Ok(DocumentAccess::Comment)
    );
    assert_eq!(
        access(false, Some(Comment), Some(Read)),
        Ok(DocumentAccess::Comment)
    );
}

#[test]
fn comment_boundary() {
    assert_eq!(may_comment(DocumentAccess::Read), Err(NotFound));
    assert_eq!(may_comment(DocumentAccess::Comment), Ok(()));
    assert_eq!(may_comment(DocumentAccess::Owner), Ok(()));
}

#[test]
fn removal_boundary() {
    assert_eq!(may_remove_comment(false, true), Ok(()));
    assert_eq!(may_remove_comment(true, false), Ok(()));
    assert_eq!(may_remove_comment(false, false), Err(NotFound));
}

#[test]
fn recipient_boundary() {
    assert!(valid_recipient(255, true, false));
    assert!(!valid_recipient(256, true, false));
    assert!(!valid_recipient(0, true, false));
    assert!(!valid_recipient(3, false, false));
    assert!(!valid_recipient(3, true, true));
}

#[test]
fn publication_boundary() {
    assert_eq!(publication(true, None), Ok(()));
    assert_eq!(publication(false, None), Err(NotFound));
    assert_eq!(publication(true, Some((true, true))), Ok(()));
    assert_eq!(publication(true, Some((true, false))), Err(NotFound));
    assert_eq!(publication(true, Some((false, true))), Err(NotFound));
    assert_eq!(publication(false, Some((true, true))), Err(NotFound));
}

#[test]
fn source_boundary() {
    assert!(valid_source(1, false));
    assert!(valid_source(1_048_576, false));
    assert!(!valid_source(1_048_577, false));
    assert!(!valid_source(0, false));
    assert!(!valid_source(1, true));
}

#[test]
fn request_boundary() {
    assert_eq!(owner_write(1_048_577, false), Err(SourceTooLarge));
    assert_eq!(owner_write(1_048_576, false), Err(Invalid));
    assert_eq!(owner_write(1_048_576, true), Ok(()));
    assert_eq!(owner_write(0, true), Ok(()));
}

#[test]
fn title_boundary() {
    assert!(valid_title(240, true, false));
    assert!(!valid_title(241, true, false));
    assert!(!valid_title(1, false, false));
    assert!(!valid_title(1, true, true));
}

#[test]
fn body_boundary() {
    assert!(valid_comment(8192, true, false));
    assert!(!valid_comment(8193, true, false));
    assert!(!valid_comment(1, false, false));
    assert!(!valid_comment(1, true, true));
}

#[test]
fn operation_boundary() {
    assert_eq!(operation_key(255, true), Ok(()));
    assert_eq!(operation_key(256, true), Err(Invalid));
    assert_eq!(operation_key(0, true), Err(Invalid));
    assert_eq!(operation_key(1, false), Err(Invalid));
}

#[test]
fn page_boundary() {
    assert_eq!(page_limit(50), Ok(()));
    assert_eq!(page_limit(51), Err(Invalid));
    assert_eq!(page_limit(0), Err(Invalid));
    assert_eq!(page_limit(1), Ok(()));
}

#[test]
fn revision_boundary() {
    assert_eq!(next_revision(1024, false, true, 7, Some(6)), Err(Capacity));
    assert_eq!(next_revision(1024, true, false, 7, Some(7)), Err(Capacity));
    assert_eq!(next_revision(1024, true, true, 7, Some(6)), Err(Conflict));
    assert_eq!(next_revision(1024, true, true, 7, Some(7)), Ok(8));
    assert_eq!(next_revision(1023, false, false, 7, None), Ok(8));
    assert_eq!(
        next_revision(0, false, false, u64::MAX, None),
        Err(Capacity)
    );
}

#[test]
fn history_boundary() {
    assert_eq!(append_revision(255), Ok(()));
    assert_eq!(append_revision(256), Err(Capacity));
}

#[test]
fn grant_boundary() {
    assert_eq!(grant(127, false), Ok(()));
    assert_eq!(grant(128, false), Err(Capacity));
    assert_eq!(grant(128, true), Ok(()));
}

#[test]
fn link_boundary() {
    assert_eq!(add_link(31, false), Ok(()));
    assert_eq!(add_link(31, true), Err(Conflict));
    assert_eq!(add_link(32, true), Err(Capacity));
    assert_eq!(add_link(32, false), Err(Capacity));
}

#[test]
fn target_boundary() {
    assert_eq!(comment_target(255, None, 3, true), Ok(3));
    assert_eq!(comment_target(255, Some(1), 3, true), Ok(1));
    assert_eq!(comment_target(255, Some(2), 3, false), Err(Invalid));
    assert_eq!(comment_target(256, Some(2), 3, false), Err(Capacity));
}

#[test]
fn order_boundary() {
    assert!(ordered_revision(0, 1, 1));
    assert!(ordered_revision(1, 4, 4));
    assert!(!ordered_revision(3, 3, 4));
    assert!(!ordered_revision(3, 5, 4));
}

#[test]
fn counts_boundary() {
    assert!(stored_counts(2, 1, 1, 128, 32, 256, 1024));
    assert!(stored_counts(2, 1, 1, 0, 0, 0, 1184));
    assert!(!stored_counts(2, 1, 1, 0, 0, 0, 1185));
    assert!(!stored_counts(2, 1, 1, 128, 32, 256, 1025));
    assert!(!stored_counts(2, 3, 1, 0, 0, 0, 0));
    assert!(!stored_counts(2, 1, 0, 0, 0, 0, 0));
    assert!(!stored_counts(2, 1, 257, 0, 0, 0, 0));
    assert!(!stored_counts(2, 1, 1, 129, 0, 0, 0));
    assert!(!stored_counts(2, 1, 1, 0, 33, 0, 0));
    assert!(!stored_counts(2, 1, 1, 0, 0, 257, 0));
    assert!(!stored_counts(u64::MAX, 1, 1, 0, 0, 0, 0));
}

#[test]
fn metadata_boundary() {
    assert!(metadata_fits(128, 32, 12_582_912));
    assert!(!metadata_fits(128, 32, 12_582_913));
    assert!(metadata_fits(128, 31, 12_587_008));
    assert!(!metadata_fits(128, 31, 12_587_009));
    assert!(metadata_fits(0, 0, 13_238_272));
    assert!(!metadata_fits(0, 0, 13_238_273));
}

#[test]
fn write_boundary() {
    assert!(write_fits(false, false, 1024, 12_582_912));
    assert!(!write_fits(true, false, 1025, 0));
    assert!(!write_fits(false, true, 1024, 12_582_913));
    assert!(write_fits(true, true, 1025, 12_582_913));
}

#[test]
fn replay_boundary() {
    assert_eq!(replay(false, false), Err(NotFound));
    assert_eq!(replay(false, true), Err(NotFound));
    assert_eq!(replay(true, false), Err(IdempotencyConflict));
    assert_eq!(replay(true, true), Ok(()));
}

#[test]
fn deletion_boundary() {
    assert_eq!(deletion_revision(4, 3), Err(Conflict));
    assert_eq!(deletion_revision(3, 3), Ok(4));
    assert_eq!(deletion_revision(u64::MAX, u64::MAX), Err(Capacity));
}

#[test]
fn generation_boundary() {
    assert!(!valid_generation(0));
    assert!(valid_generation(1));
    assert!(valid_generation(9_007_199_254_740_991));
    assert!(!valid_generation(9_007_199_254_740_992));
}

#[test]
fn advance_boundary() {
    assert_eq!(advance(9_007_199_254_740_990), Ok(9_007_199_254_740_991));
    assert_eq!(advance(9_007_199_254_740_991), Err(Capacity));
    assert_eq!(advance(u64::MAX), Err(Capacity));
}

#[test]
fn quota_boundary() {
    let limits = [100, 1_073_741_824, 32_768];
    assert_eq!(
        quota([99, 1_073_741_823, 32_767], [1, 1, 1], limits),
        Ok(())
    );
    assert_eq!(
        quota([100, 0, 32768], [1, 1, 1], limits),
        Err(QuotaExceeded(DocumentQuotaRefusal {
            document_count: true,
            retained_bytes: false,
            retained_objects: true,
        }))
    );
    assert_eq!(
        quota([0, u64::MAX, 0], [0, 1, 1], [u64::MAX; 3]),
        Err(QuotaExceeded(DocumentQuotaRefusal {
            document_count: false,
            retained_bytes: true,
            retained_objects: false,
        }))
    );
}

#[test]
fn hex_boundary() {
    assert!(lower_hex(b"a0f", 3));
    assert!(lower_hex(b"", 0));
    assert!(!lower_hex(b"A0f", 3));
    assert!(!lower_hex(b"a0g", 3));
    assert!(!lower_hex(b"a0f", 4));
}

#[test]
fn subject_boundary() {
    assert!(valid_subject(255, false));
    assert!(!valid_subject(256, false));
    assert!(!valid_subject(3, true));
    assert!(!valid_subject(0, false));
}

#[test]
fn principal_boundary() {
    assert_eq!(principal(true, true), Ok(()));
    assert_eq!(principal(true, false), Err(NotFound));
    assert_eq!(principal(false, true), Err(NotFound));
}

#[test]
fn update_boundary() {
    assert!(!valid_update(None, None));
    assert!(valid_update(Some(true), None));
    assert!(valid_update(None, Some(true)));
    assert!(!valid_update(Some(false), Some(true)));
    assert!(!valid_update(Some(true), Some(false)));
}

#[test]
fn origin_boundary() {
    assert!(valid_origin(None));
    assert!(valid_origin(Some((true, true))));
    assert!(!valid_origin(Some((true, false))));
    assert!(!valid_origin(Some((false, true))));
}

#[test]
fn integrity_boundary() {
    assert_eq!(source_integrity(3, 3, false), Err(Corrupt));
    assert_eq!(source_integrity(3, 2, true), Err(Corrupt));
    assert_eq!(source_integrity(1_048_576, 1_048_576, true), Ok(()));
    assert_eq!(source_integrity(1_048_577, 1_048_577, true), Err(Corrupt));
}

#[test]
fn last_boundary() {
    assert!(last_revision(5, 5, true, true, true));
    assert!(!last_revision(5, 4, true, true, true));
    assert!(!last_revision(5, 5, true, false, true));
}

#[test]
fn tombstone_boundary() {
    assert_eq!(tombstone_replay(true, false, false), Err(NotFound));
    assert_eq!(tombstone_replay(false, true, true), Err(NotFound));
    assert_eq!(
        tombstone_replay(true, true, false),
        Err(IdempotencyConflict)
    );
    assert_eq!(tombstone_replay(true, true, true), Ok(()));
}

#[test]
fn replacement_boundary() {
    assert_eq!(replacement(4, 6), Err(Corrupt));
    assert_eq!(replacement(4, 5), Ok(()));
    assert_eq!(replacement(u64::MAX, 0), Err(Corrupt));
}

#[test]
fn frame_boundary() {
    assert!(!receipt_frame(true, 1));
    assert!(receipt_frame(true, 2));
    assert!(receipt_frame(false, 1));
    assert!(receipt_frame(false, 2));
    assert!(!receipt_frame(false, 3));
}

#[test]
fn deletion_receipt_boundary() {
    assert_eq!(deletion_receipt(false, true, true, true, 1), Err(Corrupt));
    assert_eq!(deletion_receipt(false, true, true, true, 2), Ok(()));
    assert_eq!(deletion_receipt(false, true, false, true, 2), Err(Corrupt));
    assert_eq!(deletion_receipt(false, true, true, false, 2), Err(Corrupt));
    assert_eq!(deletion_receipt(false, false, true, true, 2), Err(Corrupt));
    assert_eq!(deletion_receipt(true, true, true, true, 2), Err(Corrupt));
}

#[test]
fn delete_generation_boundary() {
    assert!(!delete_generation(1));
    assert!(delete_generation(2));
    assert!(delete_generation(9_007_199_254_740_991));
    assert!(!delete_generation(9_007_199_254_740_992));
}

#[test]
fn chunk_boundary() {
    assert!(chunk_fits(5, 3, 8));
    assert!(!chunk_fits(5, 4, 8));
    assert!(!chunk_fits(usize::MAX, 1, usize::MAX - 1));
    assert!(chunk_fits(usize::MAX, 1, usize::MAX));
}

#[test]
fn page_size_boundary() {
    assert_eq!(page_size(None), 25);
    assert_eq!(page_size(Some(50)), 50);
    assert_eq!(page_size(Some(0)), 0);
}

#[test]
fn recipient_admission_boundary() {
    assert_eq!(
        recipient_admission(false, true, false),
        Err(InvalidShareRecipient)
    );
    assert_eq!(
        recipient_admission(true, true, true),
        Err(ShareRecipientUnavailable)
    );
    assert_eq!(
        recipient_admission(true, false, false),
        Err(ShareRecipientUnavailable)
    );
    assert_eq!(recipient_admission(true, false, true), Ok(()));
}

#[test]
fn publication_source_boundary() {
    assert_eq!(publication_source(true, true, 1, 1, None), Ok(()));
    assert_eq!(publication_source(true, true, 2, 2, Some(1)), Ok(()));
    assert_eq!(publication_source(true, true, 2, 1, Some(1)), Err(Corrupt));
    assert_eq!(publication_source(true, false, 1, 1, None), Err(Corrupt));
    assert_eq!(publication_source(false, true, 1, 1, None), Err(Corrupt));
    assert_eq!(publication_source(true, true, 2, 2, None), Err(Corrupt));
    assert_eq!(publication_source(true, true, 3, 3, Some(1)), Err(Corrupt));
}

#[test]
fn write_generation_boundary() {
    assert_eq!(write_generation(None), 1);
    assert_eq!(
        write_generation(Some(9_007_199_254_740_991)),
        9_007_199_254_740_991
    );
}

#[test]
fn reservation_boundary() {
    assert_eq!(reservation(true, true, true, 1), Ok(()));
    assert_eq!(reservation(true, true, true, 1_048_576), Ok(()));
    assert_eq!(reservation(true, true, true, 1_048_577), Err(Invalid));
    assert_eq!(reservation(true, true, true, 0), Err(Invalid));
    assert_eq!(reservation(false, true, true, 1), Err(Invalid));
    assert_eq!(reservation(true, false, true, 1), Err(Invalid));
    assert_eq!(reservation(true, true, false, 1), Err(Invalid));
}

#[test]
fn tombstone_revision_boundary() {
    assert!(!tombstone_revision(0, 1));
    assert!(tombstone_revision(1, 2));
    assert!(!tombstone_revision(1, 3));
    assert!(!tombstone_revision(u64::MAX, 0));
}

#[test]
fn deletion_available_boundary() {
    assert!(!deletion_available(true, false));
    assert!(!deletion_available(false, true));
    assert!(deletion_available(true, true));
}

#[test]
fn activation_boundary() {
    assert_eq!(activation(false, false, false, None), Ok(false));
    assert_eq!(activation(true, true, true, Some(true)), Ok(true));
    assert_eq!(activation(true, false, false, None), Err(Unavailable));
    assert_eq!(activation(false, true, false, None), Err(Unavailable));
    assert_eq!(activation(false, false, true, None), Err(Unavailable));
    assert_eq!(
        activation(false, false, false, Some(true)),
        Err(Unavailable)
    );
    assert_eq!(
        activation(true, false, false, Some(false)),
        Err(Unavailable)
    );
}

#[test]
fn fingerprint_boundary() {
    assert_eq!(mutation_replay(false), Err(IdempotencyConflict));
    assert_eq!(mutation_replay(true), Ok(()));
}

#[test]
fn revocation_boundary() {
    assert_eq!(revocation(false), Err(NotFound));
    assert_eq!(revocation(true), Ok(()));
}

#[test]
fn renewal_boundary() {
    assert_eq!(
        renewal(SourceState::Published, Some((true, false))),
        Err(Conflict)
    );
    assert_eq!(
        renewal(SourceState::Published, Some((false, true))),
        Err(Conflict)
    );
    assert_eq!(renewal(SourceState::Published, Some((true, true))), Ok(()));
    assert_eq!(
        renewal(SourceState::DeletePending, Some((true, true))),
        Err(Conflict)
    );
    assert_eq!(renewal(SourceState::Settled, None), Err(Unavailable));
    assert_eq!(renewal(SourceState::Reserved, None), Ok(()));
}

#[test]
fn claim_boundary() {
    assert_eq!(
        delete_claim(SourceState::DeletePending, true, true, 2, Some(4)),
        Ok(4)
    );
    assert_eq!(
        delete_claim(SourceState::DeletePending, true, false, 2, Some(4)),
        Err(Conflict)
    );
    assert_eq!(
        delete_claim(SourceState::DeletePending, true, true, 2, None),
        Err(Corrupt)
    );
    assert_eq!(
        delete_claim(SourceState::Settled, false, true, 2, None),
        Err(Invalid)
    );
    assert_eq!(
        delete_claim(SourceState::Published, true, false, 2, None),
        Ok(3)
    );
    assert_eq!(
        delete_claim(
            SourceState::Reserved,
            true,
            false,
            9_007_199_254_740_991,
            None
        ),
        Err(Capacity)
    );
}

#[test]
fn settlement_boundary() {
    assert_eq!(
        settlement(SourceState::DeletePending, true, false),
        Err(Conflict)
    );
    assert_eq!(
        settlement(SourceState::DeletePending, false, true),
        Err(Conflict)
    );
    assert_eq!(settlement(SourceState::DeletePending, true, true), Ok(()));
    assert_eq!(
        settlement(SourceState::Published, true, true),
        Err(Conflict)
    );
}

#[test]
fn recreation_boundary() {
    assert_eq!(recreation(SourceState::Settled, Some(4)), Ok(5));
    assert_eq!(recreation(SourceState::Settled, None), Err(Corrupt));
    assert_eq!(
        recreation(SourceState::Settled, Some(9_007_199_254_740_991)),
        Err(Capacity)
    );
    assert_eq!(
        recreation(SourceState::DeletePending, Some(4)),
        Err(Conflict)
    );
}

#[test]
fn charge_boundary() {
    use ChargeEffect::*;
    assert_eq!(
        charge_plan([0, 0, 0], [1, 2, 1], true, 2, true),
        Ok([
            InsertDocument,
            OpenSlot,
            InsertObject,
            ChargeOwner {
                documents: 1,
                bytes: 2,
                objects: 1
            },
            ReserveAuthority { generations: true }
        ])
    );
    assert_eq!(
        charge_plan([1, 2, 1], [1, 4, 2], false, 2, false),
        Ok([
            Skip,
            Skip,
            InsertObject,
            ChargeOwner {
                documents: 0,
                bytes: 2,
                objects: 1
            },
            ReserveAuthority { generations: false }
        ])
    );
    assert_eq!(
        charge_plan([1, 2, 1], [1, 3, 2], false, 2, true),
        Err(QuotaExceeded(DocumentQuotaRefusal {
            document_count: false,
            retained_bytes: true,
            retained_objects: false,
        }))
    );
}

#[test]
fn commit_target_boundary() {
    assert_eq!(commit_target(true, true), CommitTarget::Recipient);
    assert_eq!(commit_target(true, false), CommitTarget::Recipient);
    assert_eq!(commit_target(false, true), CommitTarget::Source);
    assert_eq!(commit_target(false, false), CommitTarget::Metadata);
}
