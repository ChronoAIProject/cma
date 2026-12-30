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
