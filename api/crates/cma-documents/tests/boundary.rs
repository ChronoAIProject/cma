use cma_documents::document_artifacts::{
    listed_owner_visibility, listing_page, DocumentAccess, DocumentError::*, DocumentListing,
    DocumentPermission::*, DocumentQuery, DocumentQuotaRefusal, DocumentSourceFence,
    DocumentSourceWrite,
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

#[test]
fn mutation_policy_boundary() {
    let result = mutation_policy(&Command::Grant(
        "user".to_string(),
        GrantDocument {
            expected_revision: 9,
            permission: Read,
        },
    ));
    assert!(
        result.owner_only
            && !result.revokes_access
            && result.expected == Some(9)
            && result.operation == "grant"
    );
    let revoke = mutation_policy(&Command::Revoke("user".into(), 7));
    assert_eq!(revoke.operation, "revoke");
    assert_eq!(revoke.expected, Some(7));
    assert!(revoke.revokes_access);
    let comment = mutation_policy(&Command::Comment(CreateDocumentComment {
        body: "body".into(),
        document_revision: Some(3),
    }));
    assert!(!comment.owner_only);
    assert_eq!(comment.expected, None);
}

#[test]
fn direct_boundary() {
    let result = direct_permission(
        &[DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        }],
        "bob",
    );
    assert!(result.is_none());
    assert_eq!(
        direct_permission(
            &[DocumentShare {
                subject: "alice".to_string(),
                permission: Read
            }],
            "alice"
        ),
        Some(Read)
    );
}

#[test]
fn linked_boundary() {
    let result = linked_permission(
        &[StoredLink {
            metadata: DocumentLink {
                id: "link".to_string(),
                created_at: "time".to_string(),
                permission: Comment,
            },
            token_sha256: "token".to_string(),
        }],
        "other",
    );
    assert!(result.is_none());
    assert_eq!(
        linked_permission(
            &[StoredLink {
                metadata: DocumentLink {
                    id: "link".to_string(),
                    created_at: "time".to_string(),
                    permission: Comment
                },
                token_sha256: "token".to_string()
            }],
            "token"
        ),
        Some(Comment)
    );
}

#[test]
fn reference_boundary() {
    let result = references(
        &[StoredRevision {
            metadata: DocumentRevision {
                revision: 7,
                title: "title".to_string(),
                sha256: "sha".to_string(),
                size_bytes: 4,
                author_subject: "alice".to_string(),
                created_at: "time".to_string(),
            },
            object_key: "key".to_string(),
        }],
        6,
        "sha",
        4,
        "key",
    );
    assert!(!result);
    assert!(references(
        &[StoredRevision {
            metadata: DocumentRevision {
                revision: 7,
                title: "title".to_string(),
                sha256: "sha".to_string(),
                size_bytes: 4,
                author_subject: "alice".to_string(),
                created_at: "time".to_string()
            },
            object_key: "key".to_string()
        }],
        7,
        "sha",
        4,
        "key"
    ));
}

#[test]
fn renew_authority_boundary() {
    let mut a = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".to_string(),
            document_id: "doc".to_string(),
            sha256: "sha".to_string(),
            bytes: 4,
        },
        state: SourceState::Reserved,
        generation: 1,
        reservation: "first".to_string(),
        fence: 5,
        delete_generation: None,
        updated_at: 9,
        lease: None,
    };
    let result = renew_authority(&mut a, 8, Some((1, "first")));
    assert!(
        result == Ok(()) && a.state == SourceState::Published && a.fence == 6 && a.updated_at == 9
    );
    assert_eq!(
        renew_authority(&mut a, 11, Some((1, "other"))),
        Err(Conflict)
    );
}

#[test]
fn claim_authority_boundary() {
    let mut a = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".to_string(),
            document_id: "doc".to_string(),
            sha256: "sha".to_string(),
            bytes: 4,
        },
        state: SourceState::DeletePending,
        generation: 1,
        reservation: "first".to_string(),
        fence: 5,
        delete_generation: Some(2),
        updated_at: 9,
        lease: Some(Lease {
            holder: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            until: 10,
        }),
    };
    let result = claim_authority(
        &mut a,
        Lease {
            holder: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            until: 19,
        },
        10,
    );
    assert!(result == Ok(2) && a.lease.as_ref().unwrap().until == 19 && a.fence == 6);
    assert_eq!(
        a.lease.unwrap().holder,
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
}

#[test]
fn settle_authority_boundary() {
    let mut a = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".to_string(),
            document_id: "doc".to_string(),
            sha256: "sha".to_string(),
            bytes: 4,
        },
        state: SourceState::DeletePending,
        generation: 1,
        reservation: "first".to_string(),
        fence: 5,
        delete_generation: Some(2),
        updated_at: 9,
        lease: Some(Lease {
            holder: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
            until: 10,
        }),
    };
    let result = settle_authority(
        &mut a,
        2,
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    );
    assert!(
        result == Ok(()) && a.lease.is_none() && a.state == SourceState::Settled && a.fence == 6
    );
}

#[test]
fn recreate_authority_boundary() {
    let mut a = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".to_string(),
            document_id: "doc".to_string(),
            sha256: "sha".to_string(),
            bytes: 4,
        },
        state: SourceState::Settled,
        generation: 1,
        reservation: "first".to_string(),
        fence: 9007199254740991,
        delete_generation: Some(2),
        updated_at: 9,
        lease: None,
    };
    let result = recreate_authority(&mut a, 10, || "next".to_string());
    assert!(result == Err(Capacity) && a.generation == 3 && a.delete_generation == Some(2));
    assert_eq!(a.state, SourceState::Settled);
    assert_eq!(a.reservation, "first");
}

#[test]
fn maturity_boundary() {
    let result = maturity_cutoff(3600000);
    assert_eq!(result, 0);
    assert_eq!(maturity_cutoff(i64::MIN), i64::MIN);
}

#[test]
fn candidate_due_boundary() {
    let result = candidate_due(SourceState::Published, 0, 3600000);
    assert!(result);
    assert!(!candidate_due(SourceState::Published, 1, 3600000));
}

#[test]
fn claim_eligible_boundary() {
    let result = claim_eligible(SourceState::DeletePending, true, 0, 0);
    assert!(!result);
    assert!(claim_eligible(SourceState::DeletePending, false, 0, 0));
}

#[test]
fn acknowledge_delete_boundary() {
    let result = acknowledge_delete(("k", 2, "a"), ("k", 2, "b"));
    assert_eq!(result, Err(Conflict));
    assert_eq!(acknowledge_delete(("k", 2, "a"), ("k", 2, "a")), Ok(()));
}

#[test]
fn upload_receipt_boundary() {
    let result = upload_receipt(false, ("k", 4, 2, "sha"), ("k", 4, 2, "bad"), true, 2);
    assert_eq!(result, Ok([false, false, false, true, false]));
    assert_eq!(
        upload_receipt(true, ("k", 4, 2, "sha"), ("k", 4, 2, "sha"), true, 2),
        Err(Corrupt)
    );
}

#[test]
fn releasable_slot_boundary() {
    let result = releasable_slot(None);
    assert!(!result);
    assert!(releasable_slot(Some(false)));
    assert!(!releasable_slot(Some(true)));
}

#[test]
fn baseline_imported_boundary() {
    let result = baseline_imported(Some(3), Some(2));
    assert!(!result);
    assert!(baseline_imported(Some(3), Some(3)));
    assert!(!baseline_imported(Some(-1), Some(-1)));
}

#[test]
fn quota_retryable_boundary() {
    let result = quota_retryable(false, Some(11000));
    assert!(result);
    assert!(!quota_retryable(false, Some(11001)));
}

#[test]
fn retry_jitter_boundary() {
    let result = retry_jitter(8, 4);
    assert_eq!(result, 7);
    assert_eq!(retry_jitter(8, 2), 8);
}

#[test]
fn valid_custody_boundary() {
    let result = valid_custody(SourceState::Settled, 2, Some(2), 1, false);
    assert!(!result);
    assert!(valid_custody(SourceState::Settled, 2, Some(3), 1, false));
}

#[test]
fn exact_recipient_boundary() {
    let result = exact_recipient(7u64, true);
    assert!(result.is_none());
    assert_eq!(exact_recipient(7, false), Some(7));
}

#[test]
fn operation_bytes_boundary() {
    let result = operation_key_bytes(b"a b");
    assert_eq!(result, Err(Invalid));
    assert_eq!(operation_key_bytes(b"!~"), Ok(()));
}

#[test]
fn id_bytes_boundary() {
    let result = id_bytes(b"doc_00000000000000000000000000000000", b"doc_");
    assert!(result);
    assert!(!id_bytes(b"doc_00000000000000000000000000000000", b"dcm_"));
}

#[test]
fn document_path_boundary() {
    let result = document_path(
        b"documents/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        true,
    );
    assert!(!result);
    assert!(document_path(
        b"documents/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/",
        true
    ));
    assert!(document_path(b"documents/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/doc_00000000000000000000000000000000/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.md", false));
}

#[test]
fn validate_query_boundary() {
    let result = validate_query(50, None, Some((161, false)), Some("all"));
    assert_eq!(result, Err(Invalid));
    assert_eq!(
        validate_query(50, None, Some((160, false)), Some("all")),
        Ok(())
    );
}

#[test]
fn page_cursor_boundary() {
    let result = page_cursor(3, 2);
    assert_eq!(result, Ok(Some(1)));
    assert_eq!(page_cursor(4, 2), Err(Corrupt));
}

#[test]
fn select_revision_boundary() {
    let result = select_revision(
        &[StoredRevision {
            metadata: DocumentRevision {
                revision: 7,
                title: "title".to_string(),
                sha256: "sha".to_string(),
                size_bytes: 4,
                author_subject: "alice".to_string(),
                created_at: "time".to_string(),
            },
            object_key: "key".to_string(),
        }],
        None,
        7,
    );
    assert_eq!(result, Ok(0));
    assert_eq!(
        select_revision(
            &[StoredRevision {
                metadata: DocumentRevision {
                    revision: 7,
                    title: "title".to_string(),
                    sha256: "sha".to_string(),
                    size_bytes: 4,
                    author_subject: "alice".to_string(),
                    created_at: "time".to_string()
                },
                object_key: "key".to_string()
            }],
            Some(6),
            7
        ),
        Err(NotFound)
    );
}

#[test]
fn delete_admission_boundary() {
    let result = delete_admission(Some(7u64), false);
    assert_eq!(result, Ok(Some(7)));
    assert_eq!(delete_admission::<u8>(None, false), Err(Unavailable));
}

#[test]
fn evict_token_boundary() {
    let result = evict_token(Some(2), Some(1));
    assert!(!result);
    assert!(evict_token(Some(2), Some(2)));
}

#[test]
fn commit_evidence_boundary() {
    let result = commit_evidence(true, SourceState::Settled, false, true);
    assert_eq!(result, Err(Unavailable));
    assert_eq!(
        commit_evidence(true, SourceState::Settled, true, true),
        Ok(())
    );
}

#[test]
fn reservation_action_boundary() {
    let result = reservation_action(SourceState::Settled, true, true);
    assert_eq!(result, Err(Corrupt));
    assert_eq!(
        reservation_action(SourceState::Settled, true, false),
        Ok(true)
    );
}

#[test]
fn generation_flag_boundary() {
    let result = generation_flag(true, None);
    assert_eq!(result, Err(Corrupt));
    assert_eq!(generation_flag(false, None), Ok(false));
}

#[test]
fn counter_boundary() {
    let result = counter(Some(-1));
    assert_eq!(result, Err(Corrupt));
    assert_eq!(counter(Some(0)), Ok(0));
}

#[test]
fn activation_id_boundary() {
    let result = activation_id(b"00000000-0000-0000-0000-000000000000");
    assert!(result);
    assert!(!activation_id(b"00000000-0000-0000-0000-00000000000A"));
}

#[test]
fn blob_page_boundary() {
    let result = blob_page(false, &[], Some(4097), b"documents/");
    assert_eq!(result, Err(Corrupt));
    assert_eq!(blob_page(false, &[], Some(4096), b"documents/"), Ok(()));
}

#[test]
fn prefix_boundary() {
    let result = byte_prefix(b"ab", b"ac");
    assert!(!result);
    assert!(byte_prefix(b"ab", b"a"));
}

#[test]
fn retain_share_boundary() {
    let result = retain_share(
        &DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        },
        "bob",
    );
    assert!(result);
    assert!(!retain_share(
        &DocumentShare {
            subject: "alice".to_string(),
            permission: Read
        },
        "alice"
    ));
}

#[test]
fn project_view_boundary() {
    let result = project_view(
        DocumentView {
            id: "id".to_string(),
            owner_subject: "alice".to_string(),
            title: "title".to_string(),
            revision: 7,
            source_revision: 5,
            sha256: "sha".to_string(),
            size_bytes: 4,
            created_at: "time".to_string(),
            updated_at: "time".to_string(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        Ok(DocumentAccess::Comment),
    );
    assert!(result.unwrap().access == DocumentAccess::Comment);
}

#[test]
fn listing_boundary() {
    let result = listing(
        DocumentView {
            id: "id".to_string(),
            owner_subject: "alice".to_string(),
            title: "title".to_string(),
            revision: 7,
            source_revision: 5,
            sha256: "sha".to_string(),
            size_bytes: 4,
            created_at: "time".to_string(),
            updated_at: "time".to_string(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        &[],
        "alice",
        true,
    );
    assert!(result.unwrap().access == DocumentAccess::Owner);
    assert_eq!(
        listing(
            DocumentView {
                id: "id".to_string(),
                owner_subject: "alice".to_string(),
                title: "title".to_string(),
                revision: 7,
                source_revision: 5,
                sha256: "sha".to_string(),
                size_bytes: 4,
                created_at: "time".to_string(),
                updated_at: "time".to_string(),
                origin_agent_id: None,
                access: DocumentAccess::Owner
            },
            &[],
            "bob",
            true
        ),
        Err(NotFound)
    );
}

#[test]
fn authorize_access_boundary() {
    let result = authorize_access(Ok(DocumentAccess::Read), true);
    assert_eq!(result, Err(NotFound));
    assert_eq!(authorize_access(Ok(DocumentAccess::Read), false), Ok(()));
}

#[test]
fn require_owner_boundary() {
    let result = require_owner("alice", "bob");
    assert_eq!(result, Err(NotFound));
}

#[test]
fn release_boundary() {
    let result = release(7u64, Err(NotFound));
    assert_eq!(result, Err(NotFound));
    assert_eq!(release(7, Ok(())), Ok(7));
}

#[test]
fn validate_tombstone_boundary() {
    let result = validate_tombstone(
        b"doc_00000000000000000000000000000000",
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        7,
        8,
        true,
    );
    assert_eq!(result, Ok(()));
    assert_eq!(
        validate_tombstone(
            b"doc_00000000000000000000000000000000",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            7,
            8,
            false
        ),
        Err(Corrupt)
    );
}

#[test]
fn refund_boundary() {
    let result = refund(true, 9);
    assert_eq!(result, [1, 9, 1]);
    assert_eq!(refund(false, 9), [0, 9, 1]);
}

#[test]
fn replay_evidence_boundary() {
    let result = replay_evidence("alice", "alice", true, false);
    assert_eq!(result, Err(Unavailable));
}

#[test]
fn owner_counters_boundary() {
    let result = owner_counters(Some(1), Some(3), Some(2));
    assert_eq!(result, Ok([1, 3, 2]));
    assert_eq!(owner_counters(None, Some(1), Some(3)), Err(Corrupt));
}

#[test]
fn published_reclaim_boundary() {
    let result = published_reclaim(SourceState::Published, false, false);
    assert!(!result);
}

#[test]
fn required_charge_boundary() {
    let result = required_charge(false);
    assert_eq!(result, Err(Corrupt));
}

#[test]
fn terminal_evidence_boundary() {
    let binding = TerminalIdentity {
        owner: Some("owner"),
        document: Some("doc"),
        activation: Some("base"),
        inventory: Some("x"),
    };
    let obligation = TerminalIdentity {
        inventory: Some("y"),
        ..binding
    };
    let result = terminal_evidence(true, obligation, binding, true, true, Some(2));
    assert_eq!(result, Err(Corrupt));
    assert_eq!(
        terminal_evidence(true, binding, binding, true, true, Some(2)),
        Ok(true)
    );
}

#[test]
fn option_text_boundary() {
    let result = option_text_equal(Some("a"), Some("b"));
    assert!(!result);
}

#[test]
fn slot_release_boundary() {
    let result = slot_release(false, None);
    assert!(!result);
    assert!(slot_release(true, Some(true)));
}

#[test]
fn binding_policy_boundary() {
    let result = binding_policy(false, false, true);
    assert_eq!(result, (false, true));
}

#[test]
fn permit_charge_boundary() {
    let result = permit_charge(true);
    assert_eq!(result, Err(NotFound));
}

#[test]
fn existing_charge_boundary() {
    let result = existing_charge(Some(false));
    assert_eq!(result, Err(Corrupt));
    assert_eq!(existing_charge(Some(true)), Ok(true));
    assert_eq!(existing_charge(None), Ok(false));
}

#[test]
fn retry_commit_boundary() {
    let result = retry_commit(false, true);
    assert!(result);
}

#[test]
fn row_kind_boundary() {
    let result = row_kind(Some(1), Some("owner"), "object");
    assert_eq!(result, Err(Corrupt));
}

#[test]
fn source_fence_boundary() {
    let result = source_fence(0, "bad".to_string());
    assert_eq!(result, Err(Corrupt));
    assert_eq!(
        source_fence(
            1,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()
        ),
        Ok((
            1,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()
        ))
    );
}

#[test]
fn replay_fingerprint_boundary() {
    let result = replay_fingerprint("a", "b");
    assert_eq!(result, Err(IdempotencyConflict));
}

#[test]
fn deletion_replay_boundary() {
    let result = deletion_replay("alice", "bob", "request", "request", 7, 8, 42u8);
    assert_eq!(result, Err(NotFound));
    assert_eq!(
        deletion_replay("alice", "alice", "request", "request", 7, 7, 42u8),
        Ok(42)
    );
}

#[test]
fn creation_response_boundary() {
    let view = DocumentView {
        id: "id".to_string(),
        owner_subject: "alice".to_string(),
        title: "title".to_string(),
        revision: 7,
        source_revision: 5,
        sha256: "sha".to_string(),
        size_bytes: 4,
        created_at: "time".to_string(),
        updated_at: "time".to_string(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let result = creation_response(view, "bob", "x", "x");
    assert_eq!(result, Err(NotFound));
}

#[test]
fn retry_delay_boundary() {
    let result = retry_delay(429, Some(3600000000001));
    assert_eq!(result, Some(3600000000000));
    assert_eq!(retry_delay(503, Some(1)), None);
}

#[test]
fn refresh_action_boundary() {
    let result = refresh_action(false, false, false, false);
    assert_eq!(result, Err(Unavailable));
    assert_eq!(refresh_action(false, false, true, false), Ok(false));
    assert_eq!(refresh_action(true, true, false, true), Ok(true));
}

#[test]
fn recipient_text_boundary() {
    let result = recipient_text("alice", "alice");
    assert!(!result);
    assert!(recipient_text("first last", "alice"));
    assert!(!recipient_text(" alice", "bob"));
}

#[test]
fn digest_bytes_boundary() {
    let result = digest_bytes(&[97; 63]);
    assert!(!result);
    assert!(digest_bytes(&[97; 64]));
}

#[test]
fn markdown_bytes_boundary() {
    let result = markdown_bytes(&[0]);
    assert!(!result);
    assert!(markdown_bytes(b"body"));
}

#[test]
fn subject_text_boundary() {
    let result = subject_text("\u{85}");
    assert!(!result);
    assert!(subject_text("alice"));
}

#[test]
fn title_text_boundary() {
    let result = title_text(" ");
    assert!(!result);
    assert!(!title_text("\u{3000}"));
    assert!(title_text("title"));
}

#[test]
fn document_principal_boundary() {
    let result = document_principal("alice", |_| false);
    assert_eq!(result, Err(NotFound));
    assert_eq!(document_principal("alice", |_| true), Ok(()));
}

#[test]
fn document_refund_boundary() {
    let result = document_refund(false, true, true);
    assert!(!result);
    assert!(document_refund(false, false, true));
}

#[test]
fn accept_upload_boundary() {
    let result = accept_upload([false, false, false, true, false]);
    assert_eq!(result, Err(Corrupt));
    assert_eq!(accept_upload([false; 5]), Ok(()));
}

#[test]
fn remove_share_boundary() {
    let mut shares = Vec::new();
    shares.push(DocumentShare {
        subject: "alice".to_string(),
        permission: Read,
    });
    shares.push(DocumentShare {
        subject: "bob".to_string(),
        permission: Comment,
    });
    let result = remove_share(&mut shares, "alice");
    assert!(result);
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].subject, "bob");
}

#[test]
fn references_key_boundary() {
    let row = StoredRevision {
        metadata: DocumentRevision {
            revision: 7,
            title: "title".to_string(),
            sha256: "sha".to_string(),
            size_bytes: 4,
            author_subject: "alice".to_string(),
            created_at: "time".to_string(),
        },
        object_key: "key".to_string(),
    };
    let result = references_key(&[row], "key");
    assert!(result);
}

#[test]
fn comment_history_boundary() {
    let result = comment_history(&[], &[7]);
    assert!(!result);
}

#[test]
fn edit_metadata_boundary() {
    let receipt = DocumentView {
        id: "id".to_string(),
        owner_subject: "alice".to_string(),
        title: "title".to_string(),
        revision: 7,
        source_revision: 5,
        sha256: "sha".to_string(),
        size_bytes: 4,
        created_at: "time".to_string(),
        updated_at: "time".to_string(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let proposed = DocumentView {
        source_revision: 4,
        ..receipt.clone()
    };
    let result = edit_metadata(&receipt, &proposed);
    assert_eq!(result, Err(Corrupt));
}

#[test]
fn operation_evidence_boundary() {
    let result = operation_evidence(("x", "x"), Some(("edit", Some(("edit", 6)))), 7);
    assert!(!result);
    assert!(operation_evidence(
        ("x", "y"),
        Some(("edit", Some(("edit", 7)))),
        7
    ));
}

#[test]
fn legacy_marker_boundary() {
    let result = legacy_marker(true, true);
    assert!(!result);
    assert!(legacy_marker(true, false));
}

#[test]
fn reconciled_boundary() {
    let result = reconciled(Ok(()));
    assert_eq!(result, Ok(false));
    assert_eq!(reconciled(Err(Unavailable)), Err(Unavailable));
}

#[test]
fn same_authority_boundary() {
    let current = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".to_string(),
            document_id: "doc".to_string(),
            sha256: "sha".to_string(),
            bytes: 4,
        },
        state: SourceState::Reserved,
        generation: 1,
        reservation: "first".to_string(),
        fence: 5,
        delete_generation: None,
        updated_at: 9,
        lease: None,
    };
    let selected = Authority {
        fence: 6,
        ..current.clone()
    };
    let result = same_authority(&current, &selected);
    assert!(!result);
    assert!(same_authority(&current, &current));
}

#[test]
fn legacy_candidate_boundary() {
    let result = legacy_candidate(Some(false), true);
    assert_eq!(result, Err(Corrupt));
    assert_eq!(legacy_candidate(None, true), Ok(true));
}

#[test]
fn scan_fields_boundary() {
    assert_eq!(
        ScanLane::Discovery.fields(),
        (
            "reclamation_scan_after",
            "reclamation_scan_serial",
            "object:"
        )
    );
    assert_eq!(
        ScanLane::Effect.fields(),
        (
            "reclamation_effect_after",
            "reclamation_effect_serial",
            "source_commit:"
        )
    );
}

#[test]
fn scan_label_boundary() {
    assert_eq!(ScanLane::Discovery.label(), "discovery");
    assert_eq!(ScanLane::Effect.label(), "effect");
}

#[test]
fn replay_outcome_boundary() {
    let outcome = DocumentMutation {
        document: DocumentView {
            id: "id".to_string(),
            owner_subject: "owner".to_string(),
            title: "title".to_string(),
            revision: 7,
            source_revision: 5,
            sha256: "sha".to_string(),
            size_bytes: 4,
            created_at: "start".to_string(),
            updated_at: "end".to_string(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        comment: None,
        link: None,
    };
    let result = replay_outcome(outcome, Ok(DocumentAccess::Read));
    assert_eq!(result.unwrap().document.access, DocumentAccess::Read);
}

#[test]
fn current_access_boundary() {
    let result = current_access("owner", "bob", &[], &[], None);
    assert_eq!(result, Err(NotFound));
}

#[test]
fn listing_view_boundary() {
    let metadata = DocumentView {
        id: "id".to_string(),
        owner_subject: "owner".to_string(),
        title: "title".to_string(),
        revision: 7,
        source_revision: 5,
        sha256: "sha".to_string(),
        size_bytes: 4,
        created_at: "start".to_string(),
        updated_at: "end".to_string(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let result = listing_view(metadata, &[], "owner");
    assert_eq!(result, Err(Corrupt));
}

#[test]
fn runtime_authority_boundary() {
    let result = runtime_authority(true, "owner", "agent", Some(("owner", Some("other"))));
    assert_eq!(result, Err(NotFound));
}

#[test]
fn grant_admission_boundary() {
    let result = grant_admission("owner", "owner", false, true);
    assert_eq!(result, Err(InvalidShareRecipient));
}

#[test]
fn recipient_selection_boundary() {
    let result = recipient_selection(Some(3u64), true);
    assert_eq!(result, Some(None));
}

#[test]
fn grant_set_boundary() {
    let rows = [
        DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        },
        DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        },
    ];
    let result = grant_set(&rows, "owner");
    assert!(!result);
}

#[test]
fn raw_page_boundary() {
    let result = raw_page(&["first", "second", "third"], 2);
    assert_eq!(result, Ok(Some("second")));
}

#[test]
fn new_grant_boundary() {
    let rows = [
        DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        },
        DocumentShare {
            subject: "alice".to_string(),
            permission: Read,
        },
    ];
    let result = is_new_grant(&rows, 1);
    assert!(!result);
}

#[test]
fn revoke_grants_boundary() {
    let mut rows = Vec::new();
    rows.push(DocumentShare {
        subject: "alice".to_string(),
        permission: Read,
    });
    rows.push(DocumentShare {
        subject: "bob".to_string(),
        permission: Comment,
    });
    rows.push(DocumentShare {
        subject: "alice".to_string(),
        permission: Read,
    });
    let result = revoke_grants(&mut rows, "alice");
    assert_eq!(result, Ok(()));
    assert_eq!(
        rows,
        vec![DocumentShare {
            subject: "bob".to_string(),
            permission: Comment
        }]
    );
}

#[test]
fn checked_source_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "a".repeat(64),
        document_id: format!("doc_{}", "b".repeat(32)),
        sha256: "c".repeat(64),
        bytes: 0,
    };
    assert_eq!(checked_source(&source), Err(Invalid));
}

#[test]
fn write_budget_boundary() {
    assert_eq!(write_budget(false, true, 1025), Err(Capacity));
    assert_eq!(write_budget(true, true, 1025), Ok(false));
    assert_eq!(write_budget(true, false, 1024), Ok(true));
}

#[test]
fn checked_comment_boundary() {
    assert!(!checked_comment("x\0"));
    assert!(!checked_comment("\u{2003} \r\n"));
    assert!(checked_comment("\nΩ"));
    assert!(checked_comment(&"x".repeat(8192)));
    assert!(!checked_comment(&"x".repeat(8193)));
}

#[test]
fn checked_query_boundary() {
    assert_eq!(
        checked_query(None, None, Some("\u{85}"), Some("shared")),
        Err(Invalid)
    );
    assert_eq!(
        checked_query(Some(50), None, Some(&"é".repeat(80)), Some("owned")),
        Ok(())
    );
}

#[test]
fn checked_activation_boundary() {
    let ready = |next| {
        checked_activation(
            Some(1),
            Some("activation"),
            Some("ready"),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            Some("11111111-1111-1111-1111-111111111111"),
            Some(2),
            Some(next),
        )
    };
    assert!(!ready(1));
    assert!(ready(2));
}

#[test]
fn checked_usage_boundary() {
    assert_eq!(
        checked_usage(Some(1), Some("owner"), Some(2), Some(10), Some(3)),
        Ok([2, 10, 3])
    );
    assert_eq!(
        checked_usage(Some(1), Some("owner"), Some(2), Some(-1), Some(3)),
        Err(Corrupt)
    );
}

#[test]
fn fuzzy_recipient_boundary() {
    assert!(!fuzzy_recipient("owner", "alice", true));
    assert!(!fuzzy_recipient("owner", "owner", false));
    assert!(fuzzy_recipient("owner", "alice", false));
}

#[test]
fn grant_view_boundary() {
    let result = grant_view(
        DocumentShare {
            subject: "alice".to_string(),
            permission: Comment,
        },
        None,
    );
    assert_eq!(result.subject, "alice");
    assert_eq!(result.permission, Comment);
    assert_eq!(result.display_name, None);
}

#[test]
fn grant_views_boundary() {
    let rows = vec![
        (
            DocumentShare {
                subject: "alex".into(),
                permission: Read,
            },
            None,
        ),
        (
            DocumentShare {
                subject: "bea".into(),
                permission: Comment,
            },
            Some("Bea".into()),
        ),
        (
            DocumentShare {
                subject: "chen".into(),
                permission: Read,
            },
            None,
        ),
    ];
    assert_eq!(
        grant_views(rows),
        [
            DocumentShareView {
                subject: "alex".into(),
                permission: Read,
                display_name: None
            },
            DocumentShareView {
                subject: "bea".into(),
                permission: Comment,
                display_name: Some("Bea".into())
            },
            DocumentShareView {
                subject: "chen".into(),
                permission: Read,
                display_name: None
            },
        ]
    );
    assert!(grant_views(Vec::new()).is_empty());
}

#[test]
fn bucket_retention_boundary() {
    let input: Vec<String> = ["a", "b", "b", "c"].map(String::from).into();
    assert_eq!(bucket_retention(input.clone(), Some("a")), ["b", "c"]);
    assert_eq!(bucket_retention(input.clone(), None), ["a", "b", "c"]);
    assert!(bucket_retention(input, Some("c")).is_empty());
}

#[test]
fn bucket_cursor_boundary() {
    let mut keys = vec!["first".to_string(); 256];
    assert_eq!(bucket_cursor(&keys), None);
    keys[255] = "last".to_string();
    keys.push("extra".to_string());
    assert_eq!(bucket_cursor(&keys), Some("last"));
}

#[test]
fn bucket_key_boundary() {
    assert_eq!(
        bucket_key(b"documents/invalid", b"documents/"),
        Err(Corrupt)
    );
    assert_eq!(bucket_key(b"other/invalid", b"documents/"), Ok(false));
}

#[test]
fn store_grant_boundary() {
    let mut rows = Vec::new();
    assert_eq!(store_grant(&mut rows, "alice".to_string(), Comment), Ok(()));
    assert_eq!(store_grant(&mut rows, "alice".to_string(), Read), Ok(()));
    assert_eq!(
        rows,
        vec![DocumentShare {
            subject: "alice".to_string(),
            permission: Read
        }]
    );
}

#[test]
fn unique_ids_boundary() {
    assert!(!unique_ids(&["same", "other", "same"]));
    assert!(unique_ids(&["same", "other"]));
}

#[test]
fn latest_source_boundary() {
    let live = DocumentView {
        id: "doc".into(),
        owner_subject: "owner".into(),
        title: "title".into(),
        revision: 8,
        source_revision: 7,
        sha256: "hash".into(),
        size_bytes: 3,
        created_at: "time".into(),
        updated_at: "time".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let last = DocumentRevision {
        revision: 7,
        title: "title".into(),
        sha256: "hash".into(),
        size_bytes: 4,
        created_at: "time".into(),
        author_subject: "owner".into(),
    };
    assert!(!latest_source(&live, &last));
}

#[test]
fn stored_origin_boundary() {
    let author = format!("agt_{}", "a".repeat(32));
    assert!(!stored_origin(Some(&author), None));
    assert!(stored_origin(Some(&author), Some(&author)));
    assert!(stored_origin(None, Some("legacy")));
}

#[test]
fn stored_entry_boundary() {
    let entry = StoredRevision {
        metadata: DocumentRevision {
            revision: 2,
            title: "title".into(),
            sha256: "a".repeat(64),
            size_bytes: 4,
            created_at: "time".into(),
            author_subject: "owner".into(),
        },
        object_key: "source".into(),
    };
    assert!(!stored_entry(&entry, 1, 2, "other"));
    assert!(stored_entry(&entry, 1, 2, "source"));
}

#[test]
fn claim_veto_boundary() {
    let authority = Authority {
        source: DocumentSourceReservation {
            owner_hash: "owner".into(),
            document_id: "doc".into(),
            sha256: "sha".into(),
            bytes: 4,
        },
        state: SourceState::Published,
        generation: 1,
        reservation: "id".into(),
        fence: 1,
        delete_generation: None,
        updated_at: 0,
        lease: None,
    };
    assert!(!claim_veto(&authority, true, true, false, 999999999));
}

#[test]
fn state_from_tag_boundary() {
    assert_eq!(state_from_tag("settled"), Ok(SourceState::Settled));
    assert_eq!(state_from_tag("Settled"), Err(Corrupt));
}

#[test]
fn state_tag_boundary() {
    assert_eq!(state_tag(SourceState::DeletePending), "delete_pending");
    assert_eq!(state_tag(SourceState::Reserved), "reserved");
}

#[test]
fn initial_authority_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "sha".into(),
        bytes: 4,
    };
    let result = initial_authority(source, true, "reservation".into(), 42);
    assert_eq!(result.state, SourceState::Published);
    assert_eq!(result.fence, 1);
    assert_eq!(result.generation, 1);
    assert_eq!(result.updated_at, 42);
}

#[test]
fn current_candidate_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "sha".into(),
        bytes: 4,
    };
    let authority = initial_authority(source.clone(), true, "reservation".into(), 0);
    let changed = DocumentSourceReservation { bytes: 5, ..source };
    assert_eq!(
        current_candidate(&authority, &changed, 999999999),
        Err(Corrupt)
    );
}

#[test]
fn after_cursor_boundary() {
    assert!(!after_cursor(b"object", b"object"));
    assert!(after_cursor(b"object2", b"object"));
    assert!(after_cursor(b"b", b"aa"));
    assert!(!after_cursor(b"aa", b"b"));
}

#[test]
fn error_text_boundary() {
    assert_eq!(error_text(Conflict), "Document revision changed");
    assert_eq!(
        error_text(NotFound),
        "Document is unavailable to this caller"
    );
}

#[test]
fn inventory_rows_boundary() {
    assert_eq!(inventory_rows(5, 3, 2), 10);
}

#[test]
fn accounting_evidence_boundary() {
    assert_eq!(
        accounting_evidence::<u64>("row".into(), Err(Corrupt)),
        ("row".into(), None, Some(Corrupt))
    );
    assert_eq!(
        accounting_evidence("row".into(), Ok(Some(7))),
        ("row".into(), Some(7), None)
    );
}

#[test]
fn directory_port_boundary() {
    assert_eq!(
        directory_port::<u64>(None),
        Err(RecipientDirectoryUnavailable)
    );
    assert_eq!(directory_port(Some(42)), Ok(42));
}

#[test]
fn store_link_boundary() {
    let mut links = Vec::new();
    let metadata = DocumentLink {
        id: "link".into(),
        permission: Comment,
        created_at: "time".into(),
    };
    assert_eq!(
        store_link(&mut links, "token".into(), metadata.clone()),
        Ok(())
    );
    assert_eq!(
        store_link(&mut links, "token".into(), metadata),
        Err(Conflict)
    );
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].token_sha256, "token");
}

#[test]
fn store_comment_boundary() {
    let mut comments = Vec::new();
    let value = DocumentComment {
        id: "comment".into(),
        author_subject: "author".into(),
        body: "body".into(),
        document_revision: 0,
        created_at: "time".into(),
    };
    assert_eq!(
        store_comment(&mut comments, &[], None, 1, value),
        Err(Invalid)
    );
    assert!(comments.is_empty());
}

#[test]
fn record_revision_boundary() {
    let mut live = DocumentView {
        id: "doc".into(),
        owner_subject: "owner".into(),
        title: "title".into(),
        revision: 7,
        source_revision: 3,
        sha256: "hash".into(),
        size_bytes: 4,
        created_at: "start".into(),
        updated_at: "end".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let mut rows = Vec::new();
    assert_eq!(
        record_revision(&mut rows, &mut live, "key".into(), "author".into()),
        Ok(())
    );
    assert_eq!(live.source_revision, 7);
    assert_eq!(rows[0].metadata.revision, 7);
    assert_eq!(rows[0].metadata.created_at, "end");
}

#[test]
fn comment_removal_boundary() {
    let row = DocumentComment {
        id: "comment".into(),
        author_subject: "author".into(),
        body: "body".into(),
        document_revision: 1,
        created_at: "time".into(),
    };
    assert_eq!(
        comment_removal(&[], "missing", "owner", "owner"),
        Err(NotFound)
    );
    assert_eq!(
        comment_removal(&[row], "comment", "owner", "other"),
        Err(NotFound)
    );
}

#[test]
fn publication_custody_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "hash".into(),
        bytes: 1,
    };
    let authority = Authority {
        generation: 2,
        ..initial_authority(source.clone(), true, "stored".into(), 0)
    };
    assert_eq!(
        publication_custody(&authority, &source, Some((2, "other")), false),
        Err(Unavailable)
    );
    assert_eq!(
        publication_custody(&authority, &source, Some((2, "stored")), false),
        Ok(())
    );
    assert_eq!(
        publication_custody(&authority, &source, None, false),
        Err(Unavailable)
    );
}

#[test]
fn claim_target_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "hash".into(),
        bytes: 1,
    };
    let authority = initial_authority(source, false, "held".into(), 0);
    let row = StoredRevision {
        object_key: "target".into(),
        metadata: DocumentRevision {
            revision: 1,
            title: "title".into(),
            sha256: "hash".into(),
            size_bytes: 1,
            created_at: "time".into(),
            author_subject: "owner".into(),
        },
    };
    let history = [row];
    assert!(!claim_target(
        &authority,
        Some(&history),
        false,
        "target",
        3_600_000
    ));
    assert!(claim_target(
        &authority,
        Some(&history),
        false,
        "other",
        3_600_000
    ));
}

#[test]
fn owner_fenced_boundary() {
    assert_eq!(owner_fenced(0), Err(Corrupt));
    assert_eq!(owner_fenced(1), Ok(()));
    assert_eq!(owner_fenced(2), Err(Corrupt));
}

#[test]
fn reservation_written_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "hash".into(),
        bytes: 1,
    };
    let authority = initial_authority(source, true, "stored".into(), 0);
    assert_eq!(reservation_written(authority.clone(), 0), Err(Unavailable));
    assert_eq!(reservation_written(authority.clone(), 1), Ok(authority));
}

#[test]
fn legacy_reservation_boundary() {
    assert_eq!(legacy_reservation(Some(true), false, true), Err(Corrupt));
    assert_eq!(legacy_reservation(Some(true), true, true), Ok(Some(true)));
    assert_eq!(legacy_reservation(None, false, true), Ok(Some(false)));
    assert_eq!(legacy_reservation(Some(true), true, false), Ok(None));
}

#[test]
fn legacy_blob_write_boundary() {
    assert_eq!(legacy_blob_write(1), Ok(()));
    assert_eq!(legacy_blob_write(2), Err(Unavailable));
}

#[test]
fn delete_http_status_boundary() {
    assert_eq!(delete_http_status(200), Some(true));
    assert_eq!(delete_http_status(204), Some(true));
    assert_eq!(delete_http_status(404), Some(false));
    assert_eq!(delete_http_status(429), None);
}

#[test]
fn claim_plan_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "hash".into(),
        bytes: 1,
    };
    let mut authority = initial_authority(source, false, "stored".into(), 0);
    let before = authority.clone();
    let holder = "c".repeat(64);
    assert_eq!(
        claim_plan(
            &mut authority,
            0,
            ClaimRow::Legacy { present: false },
            holder.clone(),
            123
        ),
        Err(Corrupt)
    );
    assert_eq!(authority, before);
    let mut current = before;
    assert_eq!(
        claim_plan(&mut current, 1, ClaimRow::Current, holder.clone(), 123),
        Ok((ClaimWrite::ReplaceCurrent, 2, holder.clone()))
    );
    assert_eq!(
        claim_plan(
            &mut authority,
            1,
            ClaimRow::Legacy { present: false },
            holder.clone(),
            123
        ),
        Ok((ClaimWrite::Insert, 2, holder.clone()))
    );
    assert_eq!(
        authority.lease,
        Some(Lease {
            holder,
            until: 90123
        })
    );
}

#[test]
fn caller_gate_boundary() {
    assert_eq!(
        caller_gate(Err(NotFound), Err(AccountDeletionInProgress), "bad"),
        Err(NotFound)
    );
    assert_eq!(
        caller_gate(Ok(()), Err(AccountDeletionInProgress), "bad"),
        Err(AccountDeletionInProgress)
    );
}

#[test]
fn fresh_delivery_boundary() {
    assert_eq!(fresh_delivery(17, Ok(()), Err(NotFound)), Err(NotFound));
    assert_eq!(
        fresh_delivery(17, Err(NotFound), Err(Corrupt)),
        Err(NotFound)
    );
}

#[test]
fn mutation_outcome_boundary() {
    assert_eq!(mutation_outcome(3, Ok(false), 7), Err(Conflict));
    assert_eq!(mutation_outcome(2, Ok(false), 7), Ok(None));
    assert_eq!(mutation_outcome(3, Ok(true), 7), Ok(Some(7)));
    assert_eq!(mutation_outcome(0, Err(Unavailable), 7), Err(Unavailable));
}

#[test]
fn delete_outcome_boundary() {
    assert_eq!(delete_outcome(Ok(false), 7), Ok(None));
    assert_eq!(delete_outcome(Ok(true), 7), Ok(Some(7)));
    assert_eq!(delete_outcome(Err(Unavailable), 7), Err(Unavailable));
}

#[test]
fn standing_boundary() {
    assert_eq!(standing(Ok(true)), Err(AccountDeletionInProgress));
    assert_eq!(standing(Err(Unavailable)), Err(Unavailable));
}

#[test]
fn visible_listing_boundary() {
    assert_eq!(visible_listing(false, Err(Corrupt)), Err(Corrupt));
    assert_eq!(visible_listing(true, Err(Corrupt)), Ok(None));
    assert_eq!(visible_listing(false, Err(NotFound)), Ok(None));
}

#[test]
fn standing_probe_boundary() {
    assert_eq!(
        standing_probe(Some(7u64), true),
        StandingProbe::Authoritative(7)
    );
    assert_eq!(standing_probe(Some(7u64), false), StandingProbe::Cached(7));
    assert_eq!(
        standing_probe(None::<u64>, false),
        StandingProbe::Unconfigured
    );
}

#[test]
fn namespace_gate_boundary() {
    assert_eq!(
        namespace_gate(false, true, Some("invalid"), None),
        Err(Unavailable)
    );
    assert_eq!(namespace_gate(false, false, None, None), Ok(()));
}

#[test]
fn required_stored_value_boundary() {
    assert_eq!(required_stored_value(Some("owner-a")), Ok("owner-a"));
    assert_eq!(required_stored_value(Some(Vec::<u8>::new())), Ok(vec![]));
    assert_eq!(required_stored_value::<&str>(None), Err(Corrupt));
}

#[test]
fn reader_priority_boundary() {
    assert_eq!(
        reader_priority(Err(Corrupt), Ok(14000000), 0, 0),
        Err(Corrupt)
    );
    assert_eq!(reader_priority(Ok(()), Ok(14000000), 0, 0), Err(Capacity));
    assert_eq!(reader_priority(Ok(()), Err(Corrupt), 0, 0), Err(Corrupt));
}

#[test]
fn ordered_results_boundary() {
    assert_eq!(ordered_results(vec![Some(2), None, Some(1)]), vec![2, 1]);
}

#[test]
fn edit_action_boundary() {
    let command = Command::Grant(
        "alice".into(),
        GrantDocument {
            expected_revision: 3,
            permission: Read,
        },
    );
    assert_eq!(
        edit_action(&command, Err(NotFound), Some("same"), "same"),
        Err(NotFound)
    );
    assert_eq!(
        edit_action(&command, Ok(()), Some("other"), "same"),
        Err(IdempotencyConflict)
    );
    assert_eq!(
        edit_action(&command, Ok(()), Some("same"), "same"),
        Ok(EditAction::Replay)
    );
    assert_eq!(
        edit_action(&command, Ok(()), None, "same"),
        Ok(EditAction::CheckRecipient("alice"))
    );
}

#[test]
fn edit_commit_boundary() {
    let command = Command::Grant(
        "alice".into(),
        GrantDocument {
            expected_revision: 3,
            permission: Read,
        },
    );
    assert_eq!(edit_commit(&command, Err(NotFound), true), Err(NotFound));
    assert_eq!(
        edit_commit(&command, Ok(()), true),
        Ok((CommitTarget::Recipient, Some("alice")))
    );
}

#[test]
fn cache_decision_boundary() {
    assert_eq!(
        cache_decision(Some(60_000_000_000), 90_000_000_000, false, true),
        Ok((false, true))
    );
    assert_eq!(
        cache_decision(Some(60_000_000_001), 90_000_000_000, false, true),
        Ok((true, true))
    );
    assert_eq!(
        cache_decision(Some(90_000_000_000), 90_000_000_000, false, true),
        Ok((true, false))
    );
    assert_eq!(cache_decision(None, 0, true, false), Ok((false, false)));
    assert_eq!(cache_decision(None, 0, false, false), Err(Unavailable));
}

#[test]
fn token_reply_boundary() {
    assert_eq!(token_reply("token", 119), Err(Unavailable));
    assert_eq!(token_reply("token", 120), Ok(()));
    assert_eq!(token_reply("token", 86400), Ok(()));
    assert_eq!(token_reply("token", 86401), Err(Unavailable));
    assert_eq!(token_reply("", 120), Err(Unavailable));
    assert_eq!(token_reply(&"é".repeat(8192), 120), Ok(()));
    assert_eq!(token_reply(&"é".repeat(8193), 120), Err(Unavailable));
}

#[test]
fn lost_delete_boundary() {
    assert_eq!(lost_delete::<u64>(Ok(None)), Err(Conflict));
    assert_eq!(lost_delete(Ok(Some(17))), Ok(17));
    assert_eq!(lost_delete::<u64>(Err(Unavailable)), Err(Unavailable));
}

#[test]
fn reservation_choice_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "id".into(),
        sha256: "hash".into(),
        bytes: 10,
    };
    let mut authority = initial_authority(source.clone(), false, "token".into(), 5);
    assert_eq!(reservation_choice(&authority, &source, true), Ok(false));
    assert_eq!(reservation_choice(&authority, &source, false), Err(Corrupt));
    let mismatch = DocumentSourceReservation {
        bytes: 11,
        ..source.clone()
    };
    assert_eq!(
        reservation_choice(&authority, &mismatch, true),
        Err(Corrupt)
    );
    authority.state = SourceState::Settled;
    assert_eq!(reservation_choice(&authority, &source, false), Ok(true));
    assert_eq!(reservation_choice(&authority, &source, true), Err(Corrupt));
}

#[test]
fn settlement_debit_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "id".into(),
        sha256: "hash".into(),
        bytes: 5,
    };
    assert_eq!(
        settlement_debit(&source, 1, false, true, true),
        Ok([0, 5, 1])
    );
    assert_eq!(
        settlement_debit(&source, 1, false, false, true),
        Ok([1, 5, 1])
    );
    assert_eq!(
        settlement_debit(&source, 1, true, false, true),
        Ok([0, 5, 1])
    );
    assert_eq!(
        settlement_debit(&source, 1, false, false, false),
        Ok([0, 5, 1])
    );
    assert_eq!(
        settlement_debit(&source, 0, false, false, true),
        Err(Corrupt)
    );
    assert_eq!(
        settlement_debit(&source, 2, false, false, true),
        Err(Corrupt)
    );
}

#[test]
fn write_priority_boundary() {
    assert_eq!(
        write_priority(true, true, 1025, Err(Unavailable), Err(Corrupt)),
        Err(Corrupt)
    );
    assert_eq!(
        write_priority(false, true, 1025, Err(Unavailable), Err(Corrupt)),
        Err(Capacity)
    );
    assert_eq!(
        write_priority(true, false, 1024, Err(Unavailable), Err(Corrupt)),
        Err(Unavailable)
    );
    assert_eq!(
        write_priority(true, false, 1024, Ok(12582913), Err(Corrupt)),
        Err(Capacity)
    );
    assert_eq!(
        write_priority(true, false, 1024, Ok(12582912), Err(Corrupt)),
        Err(Corrupt)
    );
}

#[test]
fn revoke_links_boundary() {
    let row = |id: &str| StoredLink {
        metadata: DocumentLink {
            id: id.to_owned(),
            permission: Read,
            created_at: "time".to_string(),
        },
        token_sha256: "hash".to_string(),
    };
    let mut rows = vec![row("remove"), row("first"), row("remove"), row("second")];
    assert_eq!(revoke_links(&mut rows, "remove"), Ok(()));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].metadata.id, "first");
    assert_eq!(rows[1].metadata.id, "second");
    assert_eq!(revoke_links(&mut rows, "missing"), Err(NotFound));
    assert_eq!(rows.len(), 2);
}

#[test]
fn erase_comments_boundary() {
    let row = |id: &str| DocumentComment {
        id: id.to_owned(),
        author_subject: "author".to_string(),
        body: "text".to_string(),
        created_at: "time".to_string(),
        document_revision: 3,
    };
    let mut rows = vec![row("remove"), row("first"), row("remove"), row("second")];
    assert_eq!(
        erase_comments(&mut rows, "remove", "owner", "owner"),
        Ok(())
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "first");
    assert_eq!(rows[1].id, "second");
    assert_eq!(
        erase_comments(&mut rows, "missing", "owner", "owner"),
        Err(NotFound)
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        erase_comments(&mut rows, "first", "owner", "other"),
        Err(NotFound)
    );
    assert_eq!(rows[0].id, "first");
    assert_eq!(
        erase_comments(&mut rows, "first", "owner", "author"),
        Ok(())
    );
    assert_eq!(rows[0].id, "second");
}

#[test]
fn confirmed_delete_boundary() {
    assert_eq!(
        confirmed_delete(false, true, ("doc", 4), ("doc", 3), 2),
        Err(Corrupt)
    );
    assert_eq!(
        confirmed_delete(false, true, ("doc", 3), ("other", 3), 2),
        Err(Corrupt)
    );
    assert_eq!(
        confirmed_delete(false, true, ("doc", 3), ("doc", 3), 2),
        Ok(())
    );
    assert_eq!(
        confirmed_delete(true, true, ("doc", 3), ("doc", 3), 2),
        Err(Corrupt)
    );
}

#[test]
fn publication_input_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "id".into(),
        sha256: "hash".into(),
        bytes: 5,
    };
    let view = DocumentView {
        id: "id".into(),
        owner_subject: "alice".into(),
        title: "title".into(),
        revision: 1,
        source_revision: 1,
        sha256: "hash".into(),
        size_bytes: 5,
        created_at: "now".into(),
        updated_at: "now".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let rows = [StoredRevision {
        object_key: "key".into(),
        metadata: DocumentRevision {
            revision: 1,
            title: "title".into(),
            sha256: "hash".into(),
            size_bytes: 5,
            created_at: "now".into(),
            author_subject: "alice".into(),
        },
    }];
    assert_eq!(
        publication_input(&view, &rows, &source, "owner", "key", None),
        Ok(())
    );
    assert_eq!(
        publication_input(&view, &rows, &source, "owner", "other", None),
        Err(Corrupt)
    );
    assert_eq!(
        publication_input(&view, &rows, &source, "other", "key", None),
        Err(Corrupt)
    );
    assert_eq!(
        publication_input(&view, &rows, &source, "owner", "key", Some(1)),
        Err(Corrupt)
    );
}

#[test]
fn authority_fields_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "a".repeat(64),
        document_id: format!("doc_{}", "b".repeat(32)),
        sha256: "c".repeat(64),
        bytes: 10,
    };
    let mut authority = initial_authority(source, false, "d".repeat(64), 5);
    assert_eq!(
        authority_fields(&authority, Some(1), Some(1), "key", "key", "source_commit"),
        Ok(())
    );
    assert_eq!(
        authority_fields(&authority, Some(1), Some(2), "key", "key", "source_commit"),
        Err(Corrupt)
    );
    assert_eq!(
        authority_fields(
            &authority,
            Some(1),
            Some(1),
            "key",
            "other",
            "source_commit"
        ),
        Err(Corrupt)
    );
    authority.state = SourceState::DeletePending;
    authority.delete_generation = Some(2);
    assert_eq!(
        authority_fields(&authority, Some(1), Some(1), "key", "key", "source_commit"),
        Err(Corrupt)
    );
    authority.lease = Some(Lease {
        holder: "x".repeat(64),
        until: 9,
    });
    assert_eq!(
        authority_fields(&authority, Some(1), Some(1), "key", "key", "source_commit"),
        Err(Corrupt)
    );
}

#[test]
fn charge_selection_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "id".into(),
        sha256: "hash".into(),
        bytes: 5,
    };
    assert_eq!(
        charge_selection(true, Some(true), Some(false), [0; 3], [1; 3], &source, true),
        Err(NotFound)
    );
    assert_eq!(
        charge_selection(
            false,
            Some(true),
            Some(false),
            [0; 3],
            [1; 3],
            &source,
            true
        ),
        Ok(None)
    );
    assert_eq!(
        charge_selection(false, Some(false), None, [0; 3], [10; 3], &source, true),
        Err(Corrupt)
    );
    assert_eq!(
        charge_selection(false, None, Some(false), [0; 3], [10; 3], &source, true),
        Err(Corrupt)
    );
    assert_eq!(
        charge_selection(false, None, Some(true), [0; 3], [10; 3], &source, true),
        Ok(Some([
            ChargeEffect::Skip,
            ChargeEffect::Skip,
            ChargeEffect::InsertObject,
            ChargeEffect::ChargeOwner {
                documents: 0,
                bytes: 5,
                objects: 1
            },
            ChargeEffect::ReserveAuthority { generations: true },
        ]))
    );
}

#[test]
fn page_window_boundary() {
    assert_eq!(page_window(vec![9, 4], 1), (vec![9], true));
    assert_eq!(page_window(vec![9, 4], 2), (vec![9, 4], false));
    assert_eq!(page_window(vec![9, 4], 3), (vec![9, 4], false));
    assert_eq!(page_window(vec![9, 4], 0), (vec![], true));
}

#[test]
fn upload_confirmation_boundary() {
    assert_eq!(
        upload_confirmation(false, ("key", 7, 2, "bad"), ("key", 7, 2, "good"), true, 2),
        Ok(([false, false, false, true, false], Err(Corrupt)))
    );
    assert_eq!(
        upload_confirmation(true, ("key", 7, 2, "good"), ("key", 7, 2, "good"), true, 2),
        Err(Corrupt)
    );
    assert_eq!(
        upload_confirmation(false, ("key", 7, 2, "good"), ("key", 7, 2, "good"), true, 2),
        Ok(([false; 5], Ok(())))
    );
}

#[test]
fn fence_construction_boundary() {
    assert_eq!(DocumentSourceFence::new(0, "a".repeat(64)), Err(Corrupt));
    assert_eq!(DocumentSourceFence::new(1, "A".repeat(64)), Err(Corrupt));
    assert_eq!(
        DocumentSourceFence::new(9007199254740992, "a".repeat(64)),
        Err(Corrupt)
    );
    assert!(DocumentSourceFence::new(9007199254740991, "a".repeat(64)).is_ok());
}

#[test]
fn fence_generation_boundary() {
    let fence = DocumentSourceFence::new(2, "a".repeat(64)).unwrap();
    assert_eq!(fence.generation(), 2);
}

#[test]
fn fence_reservation_boundary() {
    let fence = DocumentSourceFence::new(2, "a".repeat(64)).unwrap();
    assert_eq!(fence.reservation_id(), "a".repeat(64));
}

#[test]
fn source_write_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "id".into(),
        sha256: "hash".into(),
        bytes: 1,
    };
    let mut write = DocumentSourceWrite {
        source,
        fence: None,
    };
    assert_eq!(write.generation(), 1);
    write.fence = Some(DocumentSourceFence::new(2, "a".repeat(64)).unwrap());
    assert_eq!(write.generation(), 2);
}

#[test]
fn query_limit_boundary() {
    assert_eq!(DocumentQuery::default().limit(), 25);
    assert_eq!(
        DocumentQuery {
            limit: Some(50),
            ..Default::default()
        }
        .limit(),
        50
    );
}

#[test]
fn query_fields_boundary() {
    assert_eq!(
        DocumentQuery {
            limit: Some(0),
            ..Default::default()
        }
        .validate(),
        Err(Invalid)
    );
    assert_eq!(
        DocumentQuery {
            cursor: Some("bad".into()),
            ..Default::default()
        }
        .validate(),
        Err(Invalid)
    );
    assert_eq!(
        DocumentQuery {
            q: Some("x".repeat(161)),
            ..Default::default()
        }
        .validate(),
        Err(Invalid)
    );
    assert_eq!(
        DocumentQuery {
            scope: Some("other".into()),
            ..Default::default()
        }
        .validate(),
        Err(Invalid)
    );
    assert_eq!(DocumentQuery::default().validate(), Ok(()));
}

#[test]
fn listing_projection_boundary() {
    let metadata = DocumentView {
        id: String::new(),
        owner_subject: "owner".into(),
        title: "Title".into(),
        revision: 1,
        source_revision: 1,
        sha256: "hash".into(),
        size_bytes: 3,
        created_at: "time".into(),
        updated_at: "time".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let row = DocumentListing {
        metadata,
        shares: vec![],
    };
    assert_eq!(row.view("owner"), Err(Corrupt));
}

#[test]
fn listed_owner_visibility_boundary() {
    let row = DocumentListing {
        metadata: DocumentView {
            id: String::new(),
            owner_subject: "owner".into(),
            title: "Title".into(),
            revision: 1,
            source_revision: 1,
            sha256: "hash".into(),
            size_bytes: 3,
            created_at: "time".into(),
            updated_at: "time".into(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        shares: vec![],
    };
    assert_eq!(
        listed_owner_visibility(row.clone(), "reader", true),
        Ok(None)
    );
    assert_eq!(listed_owner_visibility(row, "reader", false), Err(Corrupt));
}

#[test]
fn listing_page_boundary() {
    let row = |id: &str| DocumentListing {
        metadata: DocumentView {
            id: id.into(),
            owner_subject: "owner".into(),
            title: "Title".into(),
            revision: 1,
            source_revision: 1,
            sha256: "hash".into(),
            size_bytes: 3,
            created_at: "time".into(),
            updated_at: "time".into(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        shares: vec![],
    };
    let rows = vec![row("first"), row("second"), row("third")];
    let (page, next) = listing_page(rows.clone(), 2).unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0].metadata.id, "first");
    assert_eq!(page[1].metadata.id, "second");
    assert_eq!(next.as_deref(), Some("second"));
    assert_eq!(listing_page(rows.clone(), 3).unwrap().1, None);
    assert!(matches!(listing_page(rows, 1), Err(Corrupt)));
}

#[test]
fn source_identity_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc".into(),
        sha256: "hash".into(),
        bytes: 7,
    };
    assert!(source_identity(&source, &source));
    assert!(!source_identity(
        &source,
        &DocumentSourceReservation {
            bytes: 8,
            ..source.clone()
        }
    ));
    assert!(!source_identity(
        &source,
        &DocumentSourceReservation {
            document_id: "other".into(),
            ..source.clone()
        }
    ));
    assert!(!source_identity(
        &source,
        &DocumentSourceReservation {
            owner_hash: "other".into(),
            ..source.clone()
        }
    ));
    assert!(!source_identity(
        &source,
        &DocumentSourceReservation {
            sha256: "other".into(),
            ..source.clone()
        }
    ));
}

#[test]
fn deletion_fence_boundary() {
    assert_eq!(deletion_fence(0, true, 1), Err(Conflict));
    assert_eq!(deletion_fence(2, true, 1), Err(Conflict));
    assert_eq!(deletion_fence(1, false, 1), Ok(false));
    assert_eq!(deletion_fence(1, true, 0), Ok(false));
    assert_eq!(deletion_fence(1, true, 1), Ok(true));
}

#[test]
fn grant_write_boundary() {
    assert_eq!(grant_write(true, 1), Err(ShareRecipientUnavailable));
    assert_eq!(grant_write(false, 0), Ok(false));
    assert_eq!(grant_write(false, 1), Ok(true));
    assert_eq!(grant_write(false, 2), Ok(false));
}

#[test]
fn live_permission_boundaries() {
    assert_eq!(grant_subject("owner", "recipient"), Ok(()));
    for subject in ["owner", "", " leading", "trailing ", "non-ascii-é", "a\nb"] {
        assert_eq!(grant_subject("owner", subject), Err(InvalidShareRecipient));
    }
    assert_eq!(grant_recipient_standing(false), Ok(()));
    assert_eq!(grant_recipient_standing(true), Err(ShareRecipientUnavailable));
    assert_eq!(live_document_row::<u64>(Ok(None)), Ok(true));
    assert_eq!(live_document_row(Ok(Some(19))), Ok(false));
    assert_eq!(live_document_row::<u64>(Err(Corrupt)), Err(Corrupt));
}

#[test]
fn grant_retry_boundary() {
    assert_eq!(grant_retry(true, true), Err(Unavailable));
    assert_eq!(grant_retry(true, false), Err(Unavailable));
    assert_eq!(grant_retry(false, false), Err(Unavailable));
    assert_eq!(grant_retry(false, true), Ok(()));
}

#[test]
fn source_entry_boundary() {
    let row = |revision| StoredRevision {
        object_key: format!("key{revision}"),
        metadata: DocumentRevision {
            revision,
            title: "title".into(),
            sha256: "hash".into(),
            size_bytes: 5,
            created_at: "time".into(),
            author_subject: "owner".into(),
        },
    };
    let rows = [row(1), row(7), row(9)];
    assert_eq!(source_entry(&rows, None, 7).unwrap().object_key, "key7");
    assert_eq!(source_entry(&rows, Some(9), 7).unwrap().object_key, "key9");
    assert!(matches!(source_entry(&rows, Some(8), 7), Err(NotFound)));
}

#[test]
fn record_admission_boundary() {
    let view = DocumentView {
        id: "id".into(),
        owner_subject: "owner".into(),
        title: "title".into(),
        revision: 1,
        source_revision: 1,
        sha256: "hash".into(),
        size_bytes: 5,
        created_at: "now".into(),
        updated_at: "now".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let shares = [DocumentShare {
        subject: "reader".into(),
        permission: Read,
    }];
    assert_eq!(
        record_admission(&view, &shares, &[], "reader", None, false),
        Ok(())
    );
    assert_eq!(
        record_admission(&view, &shares, &[], "reader", None, true),
        Err(NotFound)
    );
    assert_eq!(
        record_admission(&view, &shares, &[], "other", None, false),
        Err(NotFound)
    );
    assert_eq!(
        record_admission(&view, &shares, &[], "owner", None, true),
        Ok(())
    );
}

#[test]
fn token_input_boundary() {
    let token = "a".repeat(64);
    assert_eq!(token_input("owner", "owner", Some(&token)), None);
    assert_eq!(
        token_input("owner", "reader", Some(&token)),
        Some(token.as_str())
    );
    assert_eq!(token_input("owner", "reader", Some("invalid")), None);
    assert_eq!(token_input("owner", "reader", None), None);
}

#[test]
fn edit_revision_boundary() {
    let command = Command::Revoke("subject".into(), 6);
    assert_eq!(edit_revision(&command, 7, 1, false), Err(Conflict));
    assert_eq!(edit_revision(&command, 6, 1, false), Ok(7));
    assert_eq!(edit_revision(&command, 6, 1024, true), Ok(7));
    assert_eq!(edit_revision(&command, 6, 1024, false), Err(Capacity));
}

#[test]
fn legacy_cached_boundary() {
    assert!(!legacy_cached(60_000_000_000, "cached", None));
    assert!(legacy_cached(60_000_000_001, "cached", None));
    assert!(!legacy_cached(60_000_000_001, "cached", Some("cached")));
    assert!(legacy_cached(60_000_000_001, "cached", Some("older")));
}

#[test]
fn scan_position_boundary() {
    assert_eq!(
        scan_position(ScanLane::Discovery, None, None),
        Ok((None, 0))
    );
    assert_eq!(
        scan_position(ScanLane::Effect, Some("object:key".into()), Some(1)),
        Err(Corrupt)
    );
    assert_eq!(
        scan_position(ScanLane::Discovery, Some("object:key".into()), Some(1)),
        Ok((Some("object:key".into()), 1))
    );
    assert_eq!(
        scan_position(ScanLane::Discovery, None, Some(-1)),
        Err(Corrupt)
    );
}

#[test]
fn scan_write_boundary() {
    assert_eq!(
        scan_write(ScanLane::Effect, 0, None),
        Ok(ScanCursorWrite {
            cursor_field: "reclamation_effect_after",
            serial_field: "reclamation_effect_serial",
            expected_serial: None,
            next_serial: 1,
            next: None,
        })
    );
    assert_eq!(
        scan_write(ScanLane::Discovery, 2, Some("object:key".into())),
        Ok(ScanCursorWrite {
            cursor_field: "reclamation_scan_after",
            serial_field: "reclamation_scan_serial",
            expected_serial: Some(2),
            next_serial: 3,
            next: Some("object:key".into()),
        })
    );
    assert_eq!(
        scan_write(ScanLane::Discovery, i64::MAX as u64, None),
        Err(Capacity)
    );
}

#[test]
fn stored_links_boundary() {
    let link = StoredLink {
        metadata: DocumentLink {
            id: format!("dln_{}", "a".repeat(32)),
            permission: Read,
            created_at: "now".into(),
        },
        token_sha256: "b".repeat(64),
    };
    assert!(stored_links(std::slice::from_ref(&link)));
    assert!(!stored_links(&[link.clone(), link.clone()]));
    assert!(!stored_links(&[StoredLink {
        token_sha256: "invalid".into(),
        ..link
    }]));
}

#[test]
fn stored_comments_boundary() {
    let comment = DocumentComment {
        id: format!("dcm_{}", "a".repeat(32)),
        author_subject: "owner".into(),
        body: "body".into(),
        created_at: "now".into(),
        document_revision: 1,
    };
    let rows = [StoredRevision {
        object_key: "key".into(),
        metadata: DocumentRevision {
            revision: 1,
            title: "title".into(),
            sha256: "hash".into(),
            size_bytes: 5,
            created_at: "now".into(),
            author_subject: "owner".into(),
        },
    }];
    assert!(stored_comments(std::slice::from_ref(&comment), &rows));
    assert!(!stored_comments(std::slice::from_ref(&comment), &[]));
    assert!(!stored_comments(&[comment.clone(), comment.clone()], &rows));
    assert!(!stored_comments(
        &[DocumentComment {
            body: " ".into(),
            ..comment
        }],
        &rows
    ));
}

#[test]
fn stored_history_boundary() {
    let view = DocumentView {
        id: "id".into(),
        owner_subject: "owner".into(),
        title: "title".into(),
        revision: 1,
        source_revision: 1,
        sha256: "b".repeat(64),
        size_bytes: 5,
        created_at: "now".into(),
        updated_at: "now".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    let row = StoredRevision {
        object_key: "key".into(),
        metadata: DocumentRevision {
            revision: 1,
            title: "title".into(),
            sha256: "b".repeat(64),
            size_bytes: 5,
            created_at: "now".into(),
            author_subject: "owner".into(),
        },
    };
    assert!(stored_history(
        &view,
        std::slice::from_ref(&row),
        &["key".into()]
    ));
    assert!(!stored_history(&view, &[], &[]));
    assert!(!stored_history(
        &view,
        std::slice::from_ref(&row),
        &["other".into()]
    ));
    assert!(!stored_history(
        &view,
        &[row.clone(), row],
        &["key".into(), "key".into()]
    ));
}

#[test]
fn commit_action_boundary() {
    assert_eq!(
        commit_action(CommitState::Committed, UncertainCommit::Refuse, 19),
        Ok(CommitAction::Return(19))
    );
    assert_eq!(
        commit_action(CommitState::Retry, UncertainCommit::Reconcile, 19),
        Ok(CommitAction::Retry)
    );
    assert_eq!(
        commit_action(CommitState::Unknown, UncertainCommit::Reconcile, 19),
        Ok(CommitAction::Reconcile)
    );
    assert_eq!(
        commit_action(CommitState::Unknown, UncertainCommit::Refuse, 19),
        Err(Unavailable)
    );
    assert_eq!(
        commit_action(CommitState::Failed, UncertainCommit::Reconcile, 19),
        Err(Unavailable)
    );
}

#[test]
fn authority_replaced_boundary() {
    assert_eq!(authority_replaced(1), Ok(()));
    assert_eq!(authority_replaced(0), Err(Conflict));
    assert_eq!(authority_replaced(2), Err(Conflict));
}

#[test]
fn publication_cas_boundary() {
    assert!(!publication_cas(0));
    assert!(publication_cas(1));
    assert!(publication_cas(2));
}

#[test]
fn deletion_slot_boundary() {
    assert_eq!(deletion_slot(0), Err(Corrupt));
    assert_eq!(deletion_slot(1), Ok(()));
    assert_eq!(deletion_slot(u64::MAX), Ok(()));
}

#[test]
fn enable_generations_boundary() {
    assert_eq!(enable_generations(true, Ok(false)), Ok(true));
    assert_eq!(enable_generations(true, Ok(true)), Ok(false));
    assert_eq!(enable_generations(false, Ok(false)), Ok(false));
    assert_eq!(enable_generations(true, Err(Corrupt)), Err(Corrupt));
    assert_eq!(enable_generations(false, Err(Corrupt)), Ok(false));
}

#[test]
fn settlement_binding_boundary() {
    let original = SettlementBinding {
        activation: "activation",
        inventory: "inventory",
        namespace: "original",
        bound_at_millis: 42,
    };
    assert_eq!(settlement_binding(original, original), Ok(()));
    for changed in [
        SettlementBinding {
            activation: "different",
            ..original
        },
        SettlementBinding {
            inventory: "different",
            ..original
        },
        SettlementBinding {
            namespace: "different",
            ..original
        },
        SettlementBinding {
            bound_at_millis: 43,
            ..original
        },
    ] {
        assert_eq!(settlement_binding(original, changed), Err(Conflict));
    }
}

#[test]
fn document_debit_boundary() {
    assert_eq!(document_debit(0, None), Ok(()));
    assert_eq!(document_debit(1, Some(1)), Ok(()));
    assert_eq!(document_debit(1, Some(0)), Err(Corrupt));
    assert_eq!(document_debit(1, Some(2)), Err(Corrupt));
    assert_eq!(document_debit(0, Some(1)), Err(Corrupt));
    assert_eq!(document_debit(1, None), Err(Corrupt));
}
#[test]
fn tombstone_snapshot_boundary() {
    let original = TombstoneSnapshot {
        id: "doc_example",
        owner_hash: "owner",
        request_hash: "request",
        expected_revision: 3,
        deleted_revision: 4,
        deleted_at: "2026-01-01T00:00:00Z",
    };
    assert!(tombstone_snapshot(original, Some(original)).is_ok());
    assert_eq!(tombstone_snapshot(original, None), Err(Unavailable));
    for altered in [
        TombstoneSnapshot {
            id: "doc_other",
            ..original
        },
        TombstoneSnapshot {
            owner_hash: "other owner",
            ..original
        },
        TombstoneSnapshot {
            request_hash: "other request",
            ..original
        },
        TombstoneSnapshot {
            expected_revision: 2,
            ..original
        },
        TombstoneSnapshot {
            deleted_revision: 5,
            ..original
        },
        TombstoneSnapshot {
            deleted_at: "2026-01-02T00:00:00Z",
            ..original
        },
    ] {
        assert_eq!(
            tombstone_snapshot(original, Some(altered)),
            Err(Unavailable)
        );
    }
}

#[test]
fn confirm_deletion_marker_boundary() {
    let prior = TombstoneSnapshot {
        id: "doc_example",
        owner_hash: "owner",
        request_hash: "request",
        expected_revision: 3,
        deleted_revision: 4,
        deleted_at: "2026-01-01T00:00:00Z",
    };
    let check = tombstone_snapshot(prior, Some(prior)).unwrap();
    assert_eq!(confirm_deletion_marker(check, true), Ok(true));
    let check = tombstone_snapshot(prior, Some(prior)).unwrap();
    assert_eq!(confirm_deletion_marker(check, false), Err(Unavailable));
}

#[test]
fn deletion_obligation_fields_boundary() {
    let prior = TombstoneSnapshot {
        id: "doc_example",
        owner_hash: "owner",
        request_hash: "request",
        expected_revision: 3,
        deleted_revision: 4,
        deleted_at: "2026-01-01T00:00:00Z",
    };
    let activation_id = "12345678-1234-1234-abcd-123456789abc";
    let inventory = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let activation = DeletionActivation {
        version: Some(1),
        kind: Some("activation"),
        phase: Some("ready"),
        inventory_sha256: Some(inventory),
        activation_id: Some(activation_id),
        baseline_rows: Some(2),
        next_row: Some(2),
    };
    assert_eq!(
        deletion_obligation_fields(prior, activation),
        Ok(DeletionObligationFields {
            version: 1,
            kind: "deletion",
            owner_hash: "owner",
            document_id: "doc_example",
            request_hash: "request",
            revision: 4,
            deleted_at: "2026-01-01T00:00:00Z",
            activation_id,
            inventory_sha256: inventory,
        })
    );
    for unready in [
        DeletionActivation {
            version: Some(2),
            ..activation
        },
        DeletionActivation {
            kind: Some("document"),
            ..activation
        },
        DeletionActivation {
            phase: Some("pending"),
            ..activation
        },
        DeletionActivation {
            next_row: Some(1),
            ..activation
        },
        DeletionActivation {
            activation_id: None,
            ..activation
        },
        DeletionActivation {
            activation_id: Some("invalid"),
            ..activation
        },
        DeletionActivation {
            inventory_sha256: None,
            ..activation
        },
        DeletionActivation {
            inventory_sha256: Some("invalid"),
            ..activation
        },
    ] {
        assert_eq!(deletion_obligation_fields(prior, unready), Err(Unavailable));
    }
}

#[test]
fn deletion_owner_readback_boundary() {
    assert_eq!(deletion_owner_lookup(Ok(7)), Ok(Some(7)));
    assert_eq!(deletion_owner_lookup::<u64>(Err(NotFound)), Ok(None));
    assert_eq!(
        deletion_owner_lookup::<u64>(Err(Unavailable)),
        Err(Unavailable)
    );
    assert_eq!(deletion_owner_readback(Ok(Some(9))), Ok(9));
    assert_eq!(deletion_owner_readback::<u64>(Ok(None)), Err(NotFound));
    assert_eq!(deletion_owner_readback::<u64>(Err(Corrupt)), Err(Corrupt));
    assert_eq!(lost_delete::<u64>(Ok(None)), Err(Conflict));
}

#[test]
fn credential_replay_boundary() {
    use CredentialReplay::{Available, Used};
    let next = credential_replay(Available, 401);
    assert_eq!(next, Some(Used));
    assert_eq!(credential_replay(next.unwrap(), 401), None);
    assert_eq!(credential_replay(Available, 403), None);
    assert_eq!(credential_replay(Available, 200), None);
    assert_eq!(credential_replay(Used, 503), None);
}

#[test]
fn native_list_action_boundary() {
    use NativeListAction::{BucketFallback, Decode, Refuse};
    for status in [200, 204, 299] {
        assert_eq!(native_list_action(status), Decode);
    }
    assert_eq!(native_list_action(400), BucketFallback);
    for status in [199, 300, 401, 404, 503] {
        assert_eq!(native_list_action(status), Refuse);
    }
}

#[test]
fn stored_owner_title_boundary() {
    let mut stored = DocumentView {
        id: "doc_example".into(),
        owner_subject: "owner".into(),
        title: "Ärende".into(),
        revision: 1,
        source_revision: 1,
        sha256: "b".repeat(64),
        size_bytes: 5,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    assert!(stored_owner_title(&stored, "ärende", "ärende"));
    assert!(!stored_owner_title(&stored, "Ärende", "ärende"));
    stored.access = DocumentAccess::Read;
    assert!(!stored_owner_title(&stored, "ärende", "ärende"));
}
#[test]
fn update_title_boundary() {
    let mut title = String::from("Original");
    let mut search = String::from("original");
    let rename = UpdateDocument {
        expected_revision: 4,
        title: Some("Ärende".into()),
        markdown: None,
    };
    update_title(&rename, "ärende".into(), &mut title, &mut search);
    assert_eq!((title.as_str(), search.as_str()), ("Ärende", "ärende"));
    let unchanged = UpdateDocument {
        title: None,
        ..rename
    };
    update_title(&unchanged, "unrelated".into(), &mut title, &mut search);
    assert_eq!((title.as_str(), search.as_str()), ("Ärende", "ärende"));
}

#[test]
fn receipt_write_boundary() {
    let outcome = DocumentMutation {
        document: DocumentView {
            id: "doc_example".into(),
            owner_subject: "owner".into(),
            title: "Renamed".into(),
            revision: 2,
            source_revision: 2,
            sha256: "b".repeat(64),
            size_bytes: 5,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
            origin_agent_id: None,
            access: DocumentAccess::Owner,
        },
        comment: None,
        link: None,
    };
    let (key, receipt) = receipt_write("operation".into(), "fingerprint".into(), outcome);
    assert_eq!(key, "operation");
    assert_eq!(receipt.fingerprint, "fingerprint");
    assert_eq!(receipt.outcome.document.title, "Renamed");
    assert_eq!(receipt.outcome.document.revision, 2);
    assert!(receipt.outcome.comment.is_none());
    assert!(receipt.outcome.link.is_none());
}
#[test]
fn revision_page_boundary() {
    let rows = || {
        [2, 4, 5]
            .into_iter()
            .map(|revision| StoredRevision {
                metadata: DocumentRevision {
                    revision,
                    title: "title".into(),
                    sha256: "b".repeat(64),
                    size_bytes: 5,
                    created_at: "now".into(),
                    author_subject: "owner".into(),
                },
                object_key: "key".into(),
            })
            .collect()
    };
    let (items, next) = revision_page(rows(), 2, 1);
    assert_eq!(
        items.iter().map(|item| item.revision).collect::<Vec<_>>(),
        [4]
    );
    assert_eq!(next, Some(4));
    let (items, next) = revision_page(rows(), 4, 2);
    assert_eq!(
        items.iter().map(|item| item.revision).collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(next, None);
    let (items, next) = revision_page(rows(), 5, 2);
    assert!(items.is_empty());
    assert_eq!(next, None);
}

#[test]
fn comment_page_boundary() {
    let rows = || {
        ["a", "c", "e"]
            .into_iter()
            .map(|id| DocumentComment {
                id: id.into(),
                author_subject: "owner".into(),
                body: "text".into(),
                document_revision: 2,
                created_at: "now".into(),
            })
            .collect()
    };
    let (items, next) = comment_page(rows(), Some("a"), 1);
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["c"]
    );
    assert_eq!(next.as_deref(), Some("c"));
    let (items, next) = comment_page(rows(), Some("c"), 2);
    assert_eq!(
        items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["e"]
    );
    assert_eq!(next, None);
    let (items, next) = comment_page(rows(), Some("e"), 1);
    assert!(items.is_empty());
    assert_eq!(next, None);
}

#[test]
fn uses_source_transaction_boundary() {
    let mut write = DocumentSourceWrite {
        source: DocumentSourceReservation {
            owner_hash: "a".repeat(64),
            document_id: format!("doc_{}", "b".repeat(32)),
            sha256: "c".repeat(64),
            bytes: 1,
        },
        fence: None,
    };
    assert!(!uses_source_transaction(false, &write));
    assert!(uses_source_transaction(true, &write));
    write.fence = Some(DocumentSourceFence::new(1, "d".repeat(64)).unwrap());
    assert!(uses_source_transaction(false, &write));
    assert!(uses_source_transaction(true, &write));
}

#[test]
fn require_delete_transaction_boundary() {
    assert_eq!(require_delete_transaction(true), Ok(()));
    assert_eq!(require_delete_transaction(false), Err(Unavailable));
}

#[test]
fn deletion_audit_identity_boundary() {
    let audit = DocumentView {
        id: "doc_example".into(),
        owner_subject: "owner".into(),
        title: "Title".into(),
        revision: 9,
        source_revision: 3,
        sha256: "b".repeat(64),
        size_bytes: 5,
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-02T00:00:00Z".into(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    assert_eq!(
        deletion_audit_identity(&audit, "owner-hash", "doc_example", "owner-hash", 9),
        Ok(())
    );
    for (id, owner, revision) in [
        ("doc_other", "owner-hash", 9),
        ("doc_example", "other-owner", 9),
        ("doc_example", "owner-hash", 3),
    ] {
        assert_eq!(
            deletion_audit_identity(&audit, "owner-hash", id, owner, revision),
            Err(Corrupt)
        );
    }
}

#[test]
fn reclaim_document_plan_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "doc_example".into(),
        sha256: "digest".into(),
        bytes: 1,
    };
    assert_eq!(
        reclaim_document_plan::<u64>(&source, ReclaimDocument::Absent),
        Ok(ReclaimDocumentPlan::Return(None))
    );
    assert_eq!(
        reclaim_document_plan(
            &source,
            ReclaimDocument::Live {
                row: 7,
                owner_hash: "owner".into()
            }
        ),
        Ok(ReclaimDocumentPlan::Return(Some(7)))
    );
    assert_eq!(
        reclaim_document_plan(
            &source,
            ReclaimDocument::Live {
                row: 7,
                owner_hash: "foreign".into()
            }
        ),
        Err(Corrupt)
    );
    assert_eq!(
        reclaim_document_plan::<u64>(
            &source,
            ReclaimDocument::Audit {
                owner_hash: "owner".into()
            }
        ),
        Ok(ReclaimDocumentPlan::ReadTerminal)
    );
    assert_eq!(
        reclaim_document_plan::<u64>(
            &source,
            ReclaimDocument::Audit {
                owner_hash: "foreign".into()
            }
        ),
        Err(Corrupt)
    );
}

#[test]
fn require_reclaim_terminal_boundary() {
    assert_eq!(require_reclaim_terminal(true), Ok(()));
    assert_eq!(require_reclaim_terminal(false), Err(Corrupt));
}

#[test]
fn upload_source_admission_boundary() {
    let mut source = DocumentSourceReservation {
        owner_hash: "a".repeat(64),
        document_id: format!("doc_{}", "b".repeat(32)),
        sha256: "c".repeat(64),
        bytes: 3,
    };
    assert_eq!(upload_source_admission(&source, b"abc"), Ok(()));
    assert_eq!(upload_source_admission(&source, b"ab"), Err(Invalid));
    assert_eq!(upload_source_admission(&source, b"abcd"), Err(Invalid));
    source.sha256 = "d".repeat(63);
    assert_eq!(upload_source_admission(&source, b"abc"), Err(Invalid));
}

#[test]
fn transport_retry_available_boundary() {
    assert!(transport_retry_available(true, true, 0, 2));
    assert!(!transport_retry_available(false, true, 0, 2));
    assert!(!transport_retry_available(true, false, 0, 2));
    assert!(!transport_retry_available(true, true, 1, 2));
    assert!(!transport_retry_available(true, true, 0, 0));
    assert!(!transport_retry_available(
        true,
        true,
        usize::MAX,
        usize::MAX
    ));
}

#[test]
fn transport_retry_budget_boundary() {
    assert!(transport_retry_budget(3_000_000_000));
    assert!(transport_retry_budget(3_000_000_001));
    assert!(!transport_retry_budget(2_999_999_999));
}

#[test]
fn storage_write_access_boundary() {
    assert_eq!(storage_write_access(false), Ok(()));
    assert_eq!(storage_write_access(true), Err(Invalid));
}

#[test]
fn charge_parts_boundary() {
    assert_eq!(
        charge_parts([
            Some("object"),
            Some("owner"),
            Some("document"),
            Some("digest"),
            None
        ]),
        Ok(("owner", "document", "digest"))
    );
    assert_eq!(
        charge_parts([
            Some("object"),
            Some("owner"),
            Some("document"),
            Some("digest"),
            Some("")
        ]),
        Err(Corrupt)
    );
    assert_eq!(
        charge_parts([
            Some("owner"),
            Some("owner"),
            Some("document"),
            Some("digest"),
            None
        ]),
        Err(Corrupt)
    );
}

#[test]
fn charge_row_boundary() {
    assert_eq!(charge_row(true), Ok(()));
    assert_eq!(charge_row(false), Err(Corrupt));
}

#[test]
fn creation_admission_boundary() {
    assert_eq!(creation_admission(false), Ok(()));
    assert_eq!(creation_admission(true), Err(NotFound));
}

#[test]
fn creation_inserted_boundary() {
    assert_eq!(creation_inserted(true, 8u64), Some(8u64));
    assert_eq!(creation_inserted(false, 8u64), None);
}

#[test]
fn creation_readback_boundary() {
    assert_eq!(creation_readback(Some(9u64)), Ok(9u64));
    assert_eq!(creation_readback(None::<u64>), Err(Unavailable));
}

#[test]
fn document_insert_boundary() {
    assert_eq!(document_insert(Ok(())), Ok(true));
    assert_eq!(document_insert(Err(Some(11_000))), Ok(false));
    assert_eq!(document_insert(Err(Some(11_001))), Err(Unavailable));
    assert_eq!(document_insert(Err(None)), Err(Unavailable));
}

#[test]
fn document_replace_boundary() {
    assert!(!document_replace(0));
    assert!(document_replace(1));
    assert!(!document_replace(2));
}

#[test]
fn transaction_insert_miss_boundary() {
    assert!(transaction_insert_miss(true, false));
    assert!(!transaction_insert_miss(true, true));
    assert!(!transaction_insert_miss(false, false));
}

#[test]
fn quota_tombstone_boundary() {
    assert_eq!(quota_tombstone("one", "owner", "one", "owner"), Ok(()));
    assert_eq!(
        quota_tombstone("one", "owner", "two", "owner"),
        Err(NotFound)
    );
    assert_eq!(
        quota_tombstone("one", "foreign", "one", "owner"),
        Err(NotFound)
    );
}

#[test]
fn deletion_writer_boundary() {
    assert_eq!(deletion_writer("owner", "owner"), Ok(()));
    assert_eq!(deletion_writer("owner", "other"), Err(Corrupt));
}

#[test]
fn deletion_revision_bound_boundary() {
    assert_eq!(deletion_revision_bound(i64::MAX as u64), Ok(()));
    assert_eq!(
        deletion_revision_bound((i64::MAX as u64) + 1),
        Err(Capacity)
    );
}

#[test]
fn quota_tombstone_owner_boundary() {
    assert_eq!(quota_tombstone_owner("owner", "owner"), Ok(()));
    assert_eq!(quota_tombstone_owner("owner", "other"), Err(NotFound));
}

#[test]
fn deletion_obligation_boundary() {
    assert_eq!(deletion_obligation(true), Ok(()));
    assert_eq!(deletion_obligation(false), Err(Unavailable));
}

#[test]
fn reclaim_slot_state_boundary() {
    use cma_documents::document_artifacts::DocumentReclaimState;
    assert_eq!(
        reclaim_slot_state(Ok(false)),
        Ok(DocumentReclaimState::Released)
    );
    assert_eq!(
        reclaim_slot_state(Ok(true)),
        Ok(DocumentReclaimState::Pending)
    );
    assert_eq!(reclaim_slot_state(Err(Corrupt)), Err(Corrupt));
}

#[test]
fn manifest_length_boundary() {
    assert_eq!(manifest_length(33_554_432), Ok(()));
    assert_eq!(manifest_length(33_554_433), Err(Capacity));
}

#[test]
fn manifest_admission_boundary() {
    assert_eq!(
        manifest_admission(
            1,
            true,
            true,
            b"00000000-0000-4000-8000-000000000000",
            100_000
        ),
        Ok(())
    );
    assert_eq!(
        manifest_admission(
            1,
            true,
            false,
            b"00000000-0000-4000-8000-000000000000",
            100_000
        ),
        Err(Invalid)
    );
}

#[test]
fn baseline_scan_boundary() {
    assert_eq!(baseline_scan(100_000), Ok(()));
    assert_eq!(baseline_scan(100_001), Err(Capacity));
}

#[test]
fn baseline_duplicate_boundary() {
    assert_eq!(baseline_duplicate(false), Ok(()));
    assert_eq!(baseline_duplicate(true), Err(Invalid));
}

#[test]
fn baseline_reference_identity_boundary() {
    assert_eq!(
        baseline_reference_identity("owner", "doc", Some("owner"), Some("doc")),
        Ok(())
    );
    assert_eq!(
        baseline_reference_identity("owner", "doc", Some("other"), Some("doc")),
        Err(Corrupt)
    );
}

#[test]
fn inventory_binding_boundary() {
    assert_eq!(inventory_binding(Ok(Some("same")), "same"), Ok(()));
    assert_eq!(inventory_binding(Ok(Some("other")), "same"), Err(Conflict));
    assert_eq!(inventory_binding(Err(Corrupt), "same"), Err(Corrupt));
}

#[test]
fn baseline_resume_boundary() {
    assert_eq!(baseline_resume(Some(44), 44), Ok(44));
    assert_eq!(baseline_resume(Some(45), 44), Err(Corrupt));
    assert_eq!(baseline_resume(None, 44), Ok(0));
}

#[test]
fn baseline_checkpoint_boundary() {
    assert!(baseline_checkpoint(32, 97));
    assert!(baseline_checkpoint(97, 97));
    assert!(!baseline_checkpoint(31, 97));
}

#[test]
fn baseline_row_count_boundary() {
    assert_eq!(baseline_row_count(45, 44), Ok(()));
    assert_eq!(baseline_row_count(46, 44), Err(Corrupt));
}

#[test]
fn baseline_activation_write_boundary() {
    assert_eq!(baseline_activation_write(1), Ok(()));
    assert_eq!(baseline_activation_write(2), Err(Conflict));
}

#[test]
fn baseline_owner_delta_boundary() {
    assert_eq!(baseline_owner_delta([3, 7, 11], 5, true), Ok([4, 12, 12]));
    assert_eq!(baseline_owner_delta([3, 7, 11], 5, false), Ok([3, 12, 12]));
    assert_eq!(
        baseline_owner_delta([3, u64::MAX, 1], 1, false),
        Err(Capacity)
    );
}

#[test]
fn baseline_history_boundary() {
    assert_eq!(baseline_history(Some(1), 256), Ok(()));
    assert_eq!(baseline_history(Some(1), 257), Err(Corrupt));
    assert_eq!(baseline_history(Some(2), 1), Err(Corrupt));
}

#[test]
fn baseline_source_boundary() {
    let source = DocumentSourceReservation {
        owner_hash: "owner".into(),
        document_id: "document".into(),
        sha256: "digest".into(),
        bytes: 5,
    };
    let mut wrong = source.clone();
    wrong.bytes = 6;
    assert_eq!(
        baseline_source(&source, Some("key"), "key", Some(&source)),
        Ok(())
    );
    assert_eq!(
        baseline_source(&source, Some("key"), "key", Some(&wrong)),
        Err(Corrupt)
    );
    assert_eq!(
        baseline_source(&source, Some("other"), "key", Some(&source)),
        Err(Corrupt)
    );
}

#[test]
fn inventory_install_boundary() {
    assert_eq!(inventory_install(true, true), InventoryInstall::Ready);
    assert_eq!(
        inventory_install(false, false),
        InventoryInstall::ValidateOnly
    );
    assert_eq!(inventory_install(false, true), InventoryInstall::Install);
}

#[test]
fn baseline_empty_ledger_boundary() {
    assert_eq!(baseline_empty_ledger(false), Ok(()));
    assert_eq!(baseline_empty_ledger(true), Err(Corrupt));
}

#[test]
fn baseline_activation_phase_boundary() {
    assert!(baseline_activation_phase(Some("ready")));
    assert!(baseline_activation_phase(Some("preparing")));
    assert!(!baseline_activation_phase(Some("installed")));
}

#[test]
fn baseline_reference_required_boundary() {
    assert_eq!(baseline_reference_required(Ok(false)), Ok(true));
    assert_eq!(baseline_reference_required(Ok(true)), Ok(false));
    assert_eq!(baseline_reference_required(Err(Corrupt)), Err(Corrupt));
}

#[test]
fn baseline_activation_identity_boundary() {
    for phase in ["preparing", "ready"] {
        assert_eq!(
            baseline_activation_identity(Some("run"), Some(phase), "run"),
            Ok(())
        );
        assert_eq!(
            baseline_activation_identity(Some("other"), Some(phase), "run"),
            Err(Conflict)
        );
    }
    assert_eq!(
        baseline_activation_identity(Some("run"), None, "run"),
        Err(Conflict)
    );
}

#[test]
fn baseline_row_readback_boundary() {
    assert_eq!(baseline_row_readback(true), Ok(()));
    assert_eq!(baseline_row_readback(false), Err(Corrupt));
}

#[test]
fn baseline_cli_status_boundary() {
    assert_eq!(
        baseline_cli_status(None, true),
        Ok(BaselineCliStatus::Unprepared { dry_run: true })
    );
    assert_eq!(
        baseline_cli_status(Some((Some("preparing"), None, Some(86))), false),
        Ok(BaselineCliStatus::Prepared {
            phase: "preparing",
            dry_run: false,
            installed_rows: 0,
            baseline_rows: 86,
        })
    );
    assert_eq!(
        baseline_cli_status(Some((Some("rebuilding"), None, None)), false),
        Err("unsupported quota phase")
    );
}

#[test]
fn bind_activation_boundary() {
    let request = || NamespaceBinding {
        activation: "a",
        inventory: "i",
        namespace: "n",
    };
    assert_eq!(
        bind_activation(true, Some("a"), Some("i"), request()),
        Ok(request())
    );
    assert_eq!(
        bind_activation(true, Some("a"), Some("j"), request()),
        Err(Conflict)
    );
}

#[test]
fn binding_readback_boundary() {
    assert_eq!(binding_readback("a", "i", "a", "i", Ok(true)), Ok(()));
    assert_eq!(
        binding_readback("a", "j", "a", "i", Err(Corrupt)),
        Err(Conflict)
    );
    assert_eq!(
        binding_readback("a", "i", "a", "i", Ok(false)),
        Err(Conflict)
    );
}

#[test]
fn verify_binding_boundary() {
    assert_eq!(verify_binding(false, true, true), Ok(true));
    assert_eq!(verify_binding(true, false, false), Err(Unavailable));
    assert_eq!(verify_binding(false, true, false), Ok(false));
}

#[test]
fn reclamation_readiness_boundary() {
    assert_eq!(reclamation_readiness(true, Ok(true)), Ok(true));
    assert_eq!(reclamation_readiness(false, Err(Corrupt)), Ok(false));
    assert_eq!(reclamation_readiness(true, Err(Corrupt)), Err(Corrupt));
}

#[test]
fn require_generations_boundary() {
    assert_eq!(require_generations(true), Ok(()));
    assert_eq!(require_generations(false), Err(Unavailable));
}

#[test]
fn reclamation_entry_boundary() {
    assert_eq!(reclamation_entry(Some(Corrupt), Some(3u64)), Err(Corrupt));
    assert_eq!(reclamation_entry(None, Some(3u64)), Ok(Some(3u64)));
}

#[test]
fn reclamation_step_boundary() {
    assert_eq!(
        reclamation_step(1u64, Ok(())),
        ReclamationStep::Resolve(1u64)
    );
    assert_eq!(
        reclamation_step(2u64, Err(Corrupt)),
        ReclamationStep::Repair(2u64, Corrupt)
    );
}

#[test]
fn reclamation_last_boundary() {
    assert_eq!(reclamation_last(&[3u64, 7u64]), Some(&7u64));
    assert_eq!(reclamation_last::<u64>(&[]), None);
}

#[test]
fn reclamation_delete_boundary() {
    assert_eq!(
        reclamation_delete::<u64, u64>(Ok(3u64)),
        ReclamationDelete::Settle(3u64)
    );
    assert_eq!(
        reclamation_delete::<u64, u64>(Err((Unavailable, Some(4)))),
        ReclamationDelete::Defer {
            reason: Unavailable,
            delay: Some(4)
        },
    );
    assert_eq!(
        reclamation_delete::<u64, u64>(Err((Corrupt, None))),
        ReclamationDelete::Defer {
            reason: Corrupt,
            delay: None
        },
    );
}

#[test]
fn reclamation_effect_progress_boundary() {
    assert_eq!(reclamation_effect_progress(7, Ok(()), true), Ok((7, false)));
    assert_eq!(reclamation_effect_progress(7, Ok(()), false), Ok((7, true)));
    assert_eq!(
        reclamation_effect_progress(7, Err(Unavailable), false),
        Err(Unavailable)
    );
}

#[test]
fn indexed_listing_boundary() {
    assert_eq!(indexed_listing(Some("owned")), IndexedListing::Owned);
    assert_eq!(
        indexed_listing(Some("shared")),
        IndexedListing::SharedExcludingOwner
    );
    assert_eq!(indexed_listing(None), IndexedListing::OwnedOrShared);
}

#[test]
fn listing_search_boundary() {
    assert_eq!(listing_search(Some(" a.* ")), Some(" a.* "));
    assert_eq!(listing_search(Some("")), None);
}

#[test]
fn indexed_listing_identity_boundary() {
    let view = cma_documents::rules::DocumentView {
        id: "document".into(),
        owner_subject: "owner".into(),
        title: "Synthetic".into(),
        revision: 2,
        source_revision: 1,
        sha256: String::new(),
        size_bytes: 1,
        created_at: String::new(),
        updated_at: String::new(),
        origin_agent_id: None,
        access: DocumentAccess::Owner,
    };
    assert_eq!(
        indexed_listing_identity(Some(1), Some("document"), Some("owner"), Some(2), &view),
        Ok(())
    );
    assert_eq!(
        indexed_listing_identity(Some(1), Some("document"), Some("other"), Some(2), &view),
        Err(Corrupt)
    );
}

#[test]
fn indexed_listing_query_boundary() {
    let query = cma_documents::document_artifacts::DocumentQuery {
        limit: Some(9),
        cursor: Some("cursor".to_owned()),
        q: Some("literal.*".to_owned()),
        scope: Some("shared".to_owned()),
    };
    assert_eq!(
        indexed_listing_query("viewer", &query),
        IndexedListingQuery {
            subject: "viewer",
            scope: IndexedListing::SharedExcludingOwner,
            strictly_after: Some("cursor"),
            search: Some("literal.*"),
            fetch: 10,
        },
    );
    assert_eq!(
        indexed_listing_query(
            "viewer",
            &cma_documents::document_artifacts::DocumentQuery::default()
        )
        .fetch,
        26,
    );
}

#[test]
fn storage_scope_boundary() {
    assert_eq!(storage_scope(true), "proxy object:read object:download");
    assert_eq!(
        storage_scope(false),
        "proxy object:create object:read object:download"
    );
}

#[test]
fn storage_retry_status_boundary() {
    assert!(storage_retry_status(502));
    assert!(storage_retry_status(504));
    assert!(!storage_retry_status(505));
    assert!(!storage_retry_status(403));
}

#[test]
fn storage_retry_transport_boundary() {
    assert!(storage_retry_transport(false, false, false, true));
    assert!(!storage_retry_transport(false, false, false, false));
}

#[test]
fn storage_get_jitter_boundary() {
    assert_eq!(storage_get_jitter(200), 300);
    assert_eq!(storage_get_jitter(201), 100);
}

#[test]
fn storage_announced_length_boundary() {
    assert_eq!(storage_announced_length(None, 5), Ok(()));
    assert_eq!(storage_announced_length(Some(5), 5), Ok(()));
    assert_eq!(storage_announced_length(Some(6), 5), Err(Corrupt));
}

#[test]
fn maintenance_admission_boundary() {
    assert_eq!(maintenance_admission(false, false), Err(Unavailable));
    assert_eq!(maintenance_admission(true, false), Err(Invalid));
    assert_eq!(maintenance_admission(true, true), Ok(()));
}

#[test]
fn token_next_generation_boundary() {
    assert_eq!(token_next_generation(5), Ok(6));
    assert_eq!(token_next_generation(u64::MAX), Err(Unavailable));
}

#[test]
fn token_failed_refresh_boundary() {
    assert_eq!(token_failed_refresh(0), (1, 2));
    assert_eq!(token_failed_refresh(3), (4, 16));
    assert_eq!(token_failed_refresh(4), (5, 30));
    assert_eq!(token_failed_refresh(u32::MAX), (5, 30));
}

#[test]
fn upload_digest_suffix_boundary() {
    assert!(upload_digest_suffix(b"documents/0123.md", b"0123"));
    assert!(!upload_digest_suffix(b"documents/0124.md", b"0123"));
    assert!(!upload_digest_suffix(b"documents-0123.md", b"0123"));
}

#[test]
fn object_route_boundary() {
    assert_eq!(object_route(None), ObjectRoute::Download);
    assert_eq!(
        object_route(Some((1, true))),
        ObjectRoute::Upload {
            fenced: true,
            generation: 1,
            recreate: false
        }
    );
    assert_eq!(
        object_route(Some((2, false))),
        ObjectRoute::Upload {
            fenced: false,
            generation: 2,
            recreate: true
        }
    );
}

#[test]
fn token_refresh_outcome_boundary() {
    assert_eq!(
        token_refresh_outcome(Ok(17), 9, 3),
        TokenRefresh::Replace {
            value: 17,
            generation: 10,
            failures: 0
        }
    );
    assert_eq!(
        token_refresh_outcome(Ok(17), u64::MAX, 4),
        TokenRefresh::Keep {
            error: Unavailable,
            failures: 5,
            delay_seconds: 30
        }
    );
    assert_eq!(
        token_refresh_outcome::<u64>(Err(Corrupt), 9, 0),
        TokenRefresh::Keep {
            error: Corrupt,
            failures: 1,
            delay_seconds: 2
        }
    );
}

#[test]
fn quota_cli_requested_boundary() {
    assert!(quota_cli_requested(Some("--document-quota-status")));
    assert!(quota_cli_requested(Some("--document-quota-unknown")));
    assert!(!quota_cli_requested(Some("prefix--document-quota-status")));
    assert!(!quota_cli_requested(None));
}

#[test]
fn quota_cli_plan_boundary() {
    let activation = "f0e1d2c3-0405-0607-0809-101112131415";
    assert_eq!(
        quota_cli_plan(&["--document-quota-status"]),
        Ok(QuotaCliPlan {
            action: QuotaCliAction::Status,
            dry_run: false
        })
    );
    assert_eq!(
        quota_cli_plan(&["--document-quota-prepare", activation]),
        Ok(QuotaCliPlan {
            action: QuotaCliAction::Prepare(activation),
            dry_run: false
        })
    );
    for (mode, apply) in [("--dry-run", false), ("--apply", true)] {
        assert_eq!(
            quota_cli_plan(&["--document-quota-install", "fixture.json", mode]),
            Ok(QuotaCliPlan {
                action: QuotaCliAction::Install {
                    path: "fixture.json",
                    apply
                },
                dry_run: !apply,
            })
        );
    }
    assert_eq!(
        quota_cli_plan(&[
            "--document-quota-bind-storage",
            activation,
            "inventory",
            "namespace",
            "--writers-drained"
        ]),
        Ok(QuotaCliPlan {
            action: QuotaCliAction::Bind {
                activation,
                inventory: "inventory",
                namespace: "namespace"
            },
            dry_run: false,
        })
    );
    for arguments in [
        &["--document-quota-install", "fixture.json"][..],
        &[
            "--document-quota-install",
            "fixture.json",
            "--apply",
            "extra",
        ][..],
        &[
            "--document-quota-bind-storage",
            activation,
            "inventory",
            "namespace",
        ][..],
        &["--document-quota-prepare", "invalid"][..],
    ] {
        assert_eq!(
            quota_cli_plan(arguments),
            Err("unsupported document quota command; installation requires explicit --dry-run or --apply")
        );
    }
}

#[test]
fn quota_cli_database_boundary() {
    assert_eq!(quota_cli_database(&"a".repeat(63)), Ok(()));
    assert_eq!(quota_cli_database(&"é".repeat(31)), Ok(()));
    for name in [
        "",
        &"a".repeat(64),
        &"é".repeat(32),
        "a/b",
        "a\\b",
        "a.b",
        "a\"b",
        "a$b",
        "a\0b",
        "a\u{2003}b",
    ] {
        assert_eq!(quota_cli_database(name), Err("invalid database name"));
    }
}

#[test]
fn quota_cli_collection_boundary() {
    let required = "cma_document_quotas";
    assert_eq!(
        quota_cli_collection(&["other".into(), required.into()], required),
        Ok(())
    );
    assert_eq!(
        quota_cli_collection(&["cma_document_quotas_old".into()], required),
        Err("deploy compatible readers and initialize the quota collection first")
    );
}

#[test]
fn stored_inventory_binding_boundary() {
    assert_eq!(stored_inventory_binding(false, None, "current"), Ok(()));
    assert_eq!(
        stored_inventory_binding(true, Some("current"), "current"),
        Ok(())
    );
    assert_eq!(
        stored_inventory_binding(true, None, "current"),
        Err(Corrupt)
    );
    assert_eq!(
        stored_inventory_binding(true, Some("other"), "current"),
        Err(Conflict)
    );
}

#[test]
fn storage_binding_request_boundary() {
    let activation = b"f0e1d2c3-0405-0607-0809-101112131415";
    assert_eq!(
        storage_binding_request(activation, &[b'a'; 64], &[b'b'; 64]),
        Ok(())
    );
    assert_eq!(
        storage_binding_request(activation, &[b'a'; 64], &[b'B'; 64]),
        Err(Invalid)
    );
    assert_eq!(
        storage_binding_request(activation, &[b'A'; 64], &[b'b'; 64]),
        Err(Invalid)
    );
    assert_eq!(
        storage_binding_request(b"invalid", &[b'a'; 64], &[b'b'; 64]),
        Err(Invalid)
    );
}

#[test]
fn storage_upload_admission_boundary() {
    assert_eq!(
        storage_upload_admission(1, 1, Some((b"/a.md", b"a"))),
        Ok(())
    );
    assert_eq!(storage_upload_admission(1_048_576, 1, None), Ok(()));
    assert_eq!(
        storage_upload_admission(1, 0, Some((b"/a.md", b"a"))),
        Err(Invalid)
    );
    assert_eq!(storage_upload_admission(0, 1, None), Err(Invalid));
    assert_eq!(storage_upload_admission(1_048_577, 1, None), Err(Invalid));
    assert_eq!(
        storage_upload_admission(1, 1, Some((b"/a.md", b"b"))),
        Err(Invalid)
    );
}

#[test]
fn maintenance_listing_request_boundary() {
    let prefix = format!("documents/{}/", "a".repeat(64));
    assert_eq!(
        maintenance_listing_request(true, prefix.as_bytes(), Some(4096)),
        Ok(())
    );
    assert_eq!(
        maintenance_listing_request(true, prefix.as_bytes(), None),
        Ok(())
    );
    assert_eq!(
        maintenance_listing_request(true, prefix.as_bytes(), Some(4097)),
        Err(Invalid)
    );
    assert_eq!(
        maintenance_listing_request(true, b"documents/", None),
        Err(Invalid)
    );
    assert_eq!(
        maintenance_listing_request(false, b"documents/", Some(4097)),
        Err(Unavailable)
    );
}

#[test]
fn fenced_delete_request_boundary() {
    let key = format!(
        "documents/{}/doc_{}/{}.md",
        "a".repeat(64),
        "b".repeat(32),
        "c".repeat(64)
    );
    assert_eq!(fenced_delete_request(true, key.as_bytes(), 2), Ok(()));
    assert_eq!(fenced_delete_request(true, key.as_bytes(), 1), Err(Invalid));
    assert_eq!(
        fenced_delete_request(true, key.as_bytes(), 9_007_199_254_740_992),
        Err(Invalid)
    );
    assert_eq!(fenced_delete_request(true, b"malformed", 2), Err(Invalid));
    assert_eq!(
        fenced_delete_request(false, b"malformed", 1),
        Err(Unavailable)
    );
}

#[test]
fn deliverable_runtime_identity_preserves_each_binding_field() {
    use cma_documents::deliverable_runtime_authority::{
        deliverable_runtime_authority, DeliverableRuntimeBinding, DeliverableRuntimeIdentity,
    };
    let binding = DeliverableRuntimeBinding {
        boot_id: Some("boot-1"),
        runtime_id: "runtime",
        runtime_version: "1",
        provision_generation: Some(7),
        bound_at: "first-binding",
    };
    let origin = DeliverableRuntimeIdentity {
        sandbox_id: "sandbox",
        sandbox_created_at: "first-sandbox",
        workspace_id: "workspace",
        worktree_id: "worktree",
        agent_created_at: "first-agent",
        creation_fingerprint: "fingerprint",
        conversation: Some("native"),
        runtime: Some(binding),
    };
    assert!(deliverable_runtime_authority(origin, origin));
    let historic = DeliverableRuntimeIdentity {
        runtime: Some(DeliverableRuntimeBinding {
            boot_id: None,
            provision_generation: None,
            ..binding
        }),
        ..origin
    };
    assert!(deliverable_runtime_authority(historic, historic));

    for changed in [
        DeliverableRuntimeIdentity {
            sandbox_id: "other",
            ..origin
        },
        DeliverableRuntimeIdentity {
            sandbox_created_at: "second",
            ..origin
        },
        DeliverableRuntimeIdentity {
            workspace_id: "other",
            ..origin
        },
        DeliverableRuntimeIdentity {
            worktree_id: "other",
            ..origin
        },
        DeliverableRuntimeIdentity {
            agent_created_at: "second",
            ..origin
        },
        DeliverableRuntimeIdentity {
            creation_fingerprint: "new",
            ..origin
        },
        DeliverableRuntimeIdentity {
            conversation: None,
            ..origin
        },
        DeliverableRuntimeIdentity {
            conversation: Some("another"),
            ..origin
        },
        DeliverableRuntimeIdentity {
            runtime: None,
            ..origin
        },
    ] {
        assert!(!deliverable_runtime_authority(origin, changed));
    }
    for changed in [
        DeliverableRuntimeBinding {
            boot_id: Some("boot-2"),
            ..binding
        },
        DeliverableRuntimeBinding {
            boot_id: None,
            ..binding
        },
        DeliverableRuntimeBinding {
            runtime_id: "other",
            ..binding
        },
        DeliverableRuntimeBinding {
            runtime_version: "2",
            ..binding
        },
        DeliverableRuntimeBinding {
            provision_generation: Some(8),
            ..binding
        },
        DeliverableRuntimeBinding {
            bound_at: "second-binding",
            ..binding
        },
    ] {
        assert!(!deliverable_runtime_authority(
            origin,
            DeliverableRuntimeIdentity {
                runtime: Some(changed),
                ..origin
            },
        ));
    }
}

#[test]
fn deliverable_task_receipt_requires_exact_identity_and_next_revision() {
    use cma_documents::deliverable_receipt::{
        deliverable_task_identity, deliverable_task_revision,
    };
    assert!(deliverable_task_identity("task-a", 42, "task-a", 42));
    assert!(!deliverable_task_identity("task-a", 42, "task-b", 42));
    assert!(!deliverable_task_identity("task-a", 42, "task-a", 43));
    assert_eq!(deliverable_task_revision(0), Some(1));
    assert_eq!(deliverable_task_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(deliverable_task_revision(u64::MAX), None);
}
#[test]
fn storage_clock_order_and_bucket_suffix() {
    use cma_documents::rules::{storage_budget, storage_bucket_prefix};
    use std::cmp::Ordering::{Equal, Greater, Less};

    assert_eq!(storage_budget(Less), Ok(()));
    assert_eq!(storage_budget(Equal), Err(DocumentError::Unavailable));
    assert_eq!(storage_budget(Greater), Err(DocumentError::Unavailable));
    assert_eq!(storage_bucket_prefix(b"/objects"), Some(0));
    assert_eq!(storage_bucket_prefix("文/objects".as_bytes()), Some(3));
    assert_eq!(storage_bucket_prefix(b"objects"), None);
    assert_eq!(storage_bucket_prefix(b"/objects/"), None);
    assert_eq!(storage_bucket_prefix(b"/OBJECTS"), None);
}
#[test]
fn baseline_scan_and_checkpoint_exact_positions() {
    use cma_documents::rules::{baseline_checkpoint_position, baseline_scan_next};

    assert_eq!(baseline_scan_next(0), Ok(1));
    assert_eq!(baseline_scan_next(99_999), Ok(100_000));
    assert_eq!(baseline_scan_next(100_000), Err(DocumentError::Capacity));
    assert_eq!(baseline_scan_next(usize::MAX), Err(DocumentError::Capacity));
    assert_eq!(baseline_checkpoint_position(30, 33), None);
    assert_eq!(baseline_checkpoint_position(31, 33), Some(32));
    assert_eq!(baseline_checkpoint_position(32, 33), Some(33));
    assert_eq!(baseline_checkpoint_position(usize::MAX, 33), None);
}

#[test]
fn reclamation_uses_original_dispatch_outcomes() {
    use cma_documents::rules::*;

    assert!(!reclamation_resolve::<String>(&[]));
    assert!(reclamation_resolve(&["resolved-repair"]));
    assert_eq!(reclamation_marker::<u64>(None), ReclamationMarker::Missing);
    assert_eq!(reclamation_marker(Some((9, false))), ReclamationMarker::Legacy(9));
    assert_eq!(reclamation_marker(Some((10, true))), ReclamationMarker::Current(10));
    assert_eq!(reclamation_worker_ready(Ok(true)), Ok(()));
    assert_eq!(reclamation_worker_ready(Ok(false)), Err(DocumentError::Unavailable));
    assert_eq!(reclamation_worker_ready(Err(DocumentError::Corrupt)), Err(DocumentError::Corrupt));
    assert_eq!(reclamation_pass::<u64, ()>(Ok(Ok(()))), ReclamationPass::Completed);
    assert_eq!(reclamation_pass::<u64, ()>(Ok(Err(73))), ReclamationPass::Stopped(73));
    assert_eq!(reclamation_pass::<u64, ()>(Err(())), ReclamationPass::TimedOut);
}

#[test]
fn mongo_document_write_boundaries() {
    use cma_documents::rules::mongo_write::*;

    assert_eq!(document_attempts(), [0, 1, 2, 3, 4]);
    assert_eq!(write_failure(WriteFailure::Driver { confirmed_retry: true }), Ok(()));
    assert_eq!(write_failure(WriteFailure::Domain(Conflict)), Err(Conflict));
    assert_eq!(document_write_action(Ok(true)), DocumentWriteAction::Commit);
    assert_eq!(
        document_write_action(Ok(false)),
        DocumentWriteAction::AbortAndReturn(Ok(false))
    );
    assert_eq!(
        document_write_action(Err(WriteFailure::Driver { confirmed_retry: true })),
        DocumentWriteAction::AbortAndRetry
    );
    assert_eq!(
        document_write_action(Err(WriteFailure::Driver { confirmed_retry: false })),
        DocumentWriteAction::AbortAndReturn(Err(Unavailable))
    );
    assert_eq!(
        document_cas("document-5", "ordinary-owner", 7),
        DocumentCas { document: "document-5", owner: "ordinary-owner", expected_revision: 7 }
    );
    assert_eq!(
        owner_fence("ordinary-owner", OwnerFenceGuard::Deletion(6)),
        OwnerFence { owner_hash: "ordinary-owner", schema: None, expected_fence: Some(6), increment: 1 }
    );
    assert_eq!(
        owner_fence("ordinary-owner", OwnerFenceGuard::Publication),
        OwnerFence { owner_hash: "ordinary-owner", schema: Some(1), expected_fence: None, increment: 1 }
    );
    assert!(tombstone_version(Some(2)));
    assert!(!tombstone_version(Some(1)));
    assert!(!tombstone_version(None));
    assert_eq!(publication_binding(true, true, None), Ok(true));
    assert_eq!(publication_binding(false, true, None), Err(Corrupt));
    assert_eq!(publication_binding(false, false, None), Ok(false));
    assert_eq!(missing_source_marker(false), Ok(()));
    assert_eq!(missing_source_marker(true), Err(Corrupt));
    let metadata = DocumentView {
        id: "grant-doc".into(), owner_subject: "owner".into(), title: String::new(),
        revision: 8, source_revision: 1, sha256: String::new(), size_bytes: 0,
        created_at: String::new(), updated_at: String::new(), origin_agent_id: None, access: DocumentAccess::Owner,
    };
    let grant = grant_selector(&metadata, 7, "grantee").unwrap();
    assert_eq!((grant.document.document, grant.document.owner, grant.document.expected_revision, grant.recipient), ("grant-doc", "owner", 7, "grantee"));
    assert_eq!(grant_selector(&metadata, i64::MAX as u64 + 1, "grantee"), Err(Corrupt));
}

#[test]
fn mongo_ledger_scope_and_debit() {
    use cma_documents::rules::mongo_quota::*;
    use cma_documents::rules::DocumentSourceReservation;

    let source = DocumentSourceReservation {
        owner_hash: "owner-a".into(),
        document_id: "document-2".into(),
        sha256: "exact-digest".into(),
        bytes: 18,
    };
    let scope = charge_range(&source);
    assert_eq!((scope.owner, scope.document, scope.kind, scope.end_suffix), ("owner-a", "document-2", "object", "g"));
    let slot = publication_slot(&source);
    assert_eq!((slot.owner, slot.document, slot.kind, slot.schema), ("owner-a", "document-2", "document_publication", 1));
    let admission = owner_admission(&source);
    assert_eq!(admission.initial_usage, [0, 0, 0]);
    assert_eq!(admission.fence_increment, 1);
    assert_eq!(quota_read(false, Some(true)), QuotaRead::Disabled);
    assert_eq!(quota_read(true, Some(false)), QuotaRead::NotReady);
    assert_eq!(quota_read(true, Some(true)), QuotaRead::ReadOwner);
    assert_eq!(quota_observed_usage(None), Ok([0, 0, 0]));
    assert_eq!(quota_observed_usage(Some(Err(Corrupt))), Err(Corrupt));
    assert_eq!(quota_bound_generation(true, false, true, None), Ok((true, true)));
    assert_eq!(quota_bound_generation(false, true, false, None), Ok((false, true)));
    assert_eq!(quota_bound_generation(false, true, true, None), Err(Corrupt));
    assert_eq!(quota_attempt_budget(), 32);
    assert_eq!(quota_attempt_action(QuotaAttemptError::BodyDomain(Conflict)), QuotaAttemptAction::AbortAndReturn(Conflict));
    assert_eq!(quota_attempt_action(QuotaAttemptError::Commit { retryable: false, unknown: true }), QuotaAttemptAction::AbortAndRetry);
    assert_eq!(quota_attempt_action(QuotaAttemptError::Commit { retryable: false, unknown: false }), QuotaAttemptAction::Return(Unavailable));
    assert_eq!(quota_attempt_action(QuotaAttemptError::Commit { retryable: true, unknown: false }), QuotaAttemptAction::AbortAndRetry);
    assert_eq!((quota_retry_delay(0), quota_retry_delay(15), quota_retry_delay(u64::MAX)), (1, 16, 16));
    let release = settlement_owner(&source, 1, false, false, true).unwrap();
    assert_eq!((release.owner, release.documents, release.bytes, release.objects), ("owner-a", 1, 18, 1));
    assert_eq!(release.changes, [-1, -18, -1]);
    assert!(release.delete_document);
    let retained = settlement_owner(&source, 1, false, true, true).unwrap();
    assert_eq!(retained.changes, [0, -18, -1]);
    assert!(!retained.delete_document);
    assert_eq!(release.sufficient_operator, "$gte");
    assert_eq!(settlement_owner(&source, 0, false, false, true), Err(Corrupt));
    assert_eq!(grant_retry_delay(0, 0), None);
    assert_eq!(grant_retry_delay(1, 0x8000_0000_0000_0000), Some(11));
    assert_eq!(grant_retry_delay(4, 0xf000_0000_0000_0000), Some(95));
}

#[test]
fn mongo_authority_scan_boundaries() {
    use cma_documents::rules::mongo_authority::*;
    use cma_documents::rules::mongo_query::*;
    use core::cmp::Ordering;

    assert_eq!(decoded_field::<i64>(true, None), DecodedField::Malformed);
    assert_eq!(cursor_field::<i64>(DecodedField::Missing), Ok(None));
    assert_eq!(cursor_field::<i64>(DecodedField::Malformed), Err(Corrupt));
    assert_eq!(authority_lease(DecodedField::Value("worker"), DecodedField::Value(9)), Ok(Some(LeaseFields { holder: "worker", until: 9 })));
    assert_eq!(authority_lease(DecodedField::Value("worker"), DecodedField::Missing), Err(Corrupt));
    let source = DocumentSourceReservation { owner_hash: "owner".into(), document_id: "doc".into(), sha256: "digest".into(), bytes: 9 };
    let key = authority_key(&source);
    assert_eq!((key.prefix, key.owner, key.document, key.sha256), ("source_commit", "owner", "doc", "digest"));
    assert!(!legacy_condition(&source).version_exists);
    let retained = Authority { source, state: SourceState::Published, generation: 17, reservation: "keeper".into(), fence: 23, delete_generation: None, updated_at: 11, lease: None };
    let condition = authority_condition(&retained);
    assert_eq!((condition.version, condition.generation, condition.reservation, condition.fence, condition.state), (1, 17, "keeper", 23, "published"));
    assert!(terminal_lookup(SourceState::Published, false));
    assert!(!terminal_lookup(SourceState::Published, true));
    let repair = repair_resolution(ScanLane::Discovery, &[13], 17).unwrap();
    assert_eq!((repair.keys, repair.exclusive_millis, repair.age_operator), (&[13][..], 17, "$lt"));
    assert!(repair_resolution::<i64>(ScanLane::Discovery, &[], 17).is_none());
    assert!(namespace_mature(17, 17));
    assert!(!namespace_mature(18, 17));
    assert!(before_retry(Ordering::Less));
    assert!(!before_retry(Ordering::Equal));
    let expired = expired_source(Some("source_commit:older"), 94, 4);
    assert_eq!((expired.after, expired.before, expired.ascending, expired.through_millis, expired.limit), ("source_commit:older", "source_commit;", 1, 94, 4));
    assert_eq!((expired.expiry_operator, expired.after_operator, expired.before_operator), ("$lte", "$gt", "$lt"));
    let accounting = accounting_scan(None);
    assert_eq!((accounting.after, accounting.before, accounting.limit), ("object:", "object;", 96));
    let install = namespace_install(NamespaceBinding { activation: "a", inventory: "b", namespace: "c" });
    assert_eq!((install.id, install.phase, install.activation, install.inventory, install.namespace), ("activation", "ready", "a", "b", "c"));
    assert!(!install.namespace_exists && install.enable_generations);
    let ready = SettlementBinding { activation: "a", inventory: "b", namespace: "c", bound_at_millis: 17 };
    assert_eq!(ready_binding(ready, BindingWrite::Scan).expected_generations, Some(true));
    assert_eq!(ready_binding(ready, BindingWrite::Enable).expected_generations, None);
    assert_eq!(serial_guard(None), SerialGuard::MissingOrInitial(0));
    assert_eq!(serial_guard(Some(5)), SerialGuard::Exact(5));
}

#[test]
fn mongo_record_and_baseline_boundaries() {
    use cma_documents::rules::mongo_records::*;
    assert_eq!(bson_revision(i64::MAX as u64), Ok(i64::MAX));
    assert_eq!(bson_revision(i64::MAX as u64 + 1), Err(Corrupt));
    let shares = [
        DocumentShare { subject: "second".into(), permission: Read },
        DocumentShare { subject: "first".into(), permission: Comment },
    ];
    assert_eq!(recipient_index(&shares), ["second", "first"]);
    assert_eq!(document_envelope_keys(), ["_id", "document_schema_version", "owner_subject", "revision", "title_search", "recipient_subjects", "record"]);
    assert_eq!(document_envelope([true; 7]), Ok(()));
    assert_eq!(document_envelope([true, true, true, true, true, false, true]), Err(Corrupt));
    let plan = baseline_selectors("a", "b", 10);
    assert_eq!((plan.pending_phase, plan.ready_phase, plan.activation, plan.inventory, plan.count_limit, plan.complete_rows), ("preparing", "ready", "a", "b", 12, 10));
}
