#[test]
fn snapshot_export_receipt_checks_bound_digest_finality_and_order() {
    use cma_runtime_wire::{
        checkpoint::{CheckpointReceipt, WriterState},
        home_snapshot_export::{
            HomeSnapshotConversationIdentity, HomeSnapshotExportAuthority,
            HomeSnapshotExportBinding, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
        },
        runtime_failure::WireValueError,
    };

    struct Request([HomeSnapshotConversationIdentity; 2], bool);
    impl HomeSnapshotExportAuthority for Request {
        type Error = WireValueError;

        fn export_binding(&self) -> Result<HomeSnapshotExportBinding<'_>, Self::Error> {
            if self.1 {
                return Err(WireValueError::Unavailable("fixture binding".into()));
            }
            Ok(HomeSnapshotExportBinding {
                request_sha256: "a".repeat(64),
                snapshot_epoch: 9,
                conversations: &self.0,
            })
        }
    }

    let mut request = Request(
        ["one", "two"].map(|id| HomeSnapshotConversationIdentity {
            agent_id: id.into(),
            conversation_id: format!("session-{id}"),
        }),
        false,
    );
    let archive_digest = "b".repeat(64);
    let valid = HomeSnapshotExportReceipt {
        request_sha256: "a".repeat(64),
        checkpoint: CheckpointReceipt {
            epoch: 9,
            object_reference: format!("home-{archive_digest}.cma"),
            sha256: archive_digest,
            writers: WriterState::Resumed,
        },
        archive_bytes: 17 * 1024 * 1024 * 1024,
        conversations: request
            .0
            .iter()
            .cloned()
            .map(|identity| HomeSnapshotExportConversation {
                identity,
                archive_sha256: "c".repeat(64),
            })
            .collect(),
    };
    assert_eq!(valid.validate_for(&request), Ok(()));
    let refusal =
        WireValueError::Rejected("snapshot export authority or receipt is inconsistent".into());
    let changes: [fn(&mut HomeSnapshotExportReceipt); 14] = [
        |receipt| receipt.request_sha256.replace_range(0..1, "d"),
        |receipt| receipt.checkpoint.epoch = 10,
        |receipt| receipt.checkpoint.writers = WriterState::Held,
        |receipt| receipt.checkpoint.object_reference.push('x'),
        |receipt| {
            let reference = &mut receipt.checkpoint.object_reference;
            reference.replace_range((reference.len() - 1).., "x");
        },
        |receipt| receipt.checkpoint.sha256.make_ascii_uppercase(),
        |receipt| receipt.archive_bytes = 0,
        |receipt| receipt.archive_bytes += 1,
        |receipt| receipt.conversations.swap(0, 1),
        |receipt| receipt.conversations[1].identity.agent_id.push('x'),
        |receipt| receipt.conversations[1].identity.conversation_id.push('x'),
        |receipt| receipt.conversations.truncate(1),
        |receipt| receipt.conversations[1].archive_sha256.make_ascii_uppercase(),
        |receipt| {
            receipt.conversations[0]
                .archive_sha256
                .pop()
                .map(drop)
                .unwrap()
        },
    ];
    for change in changes {
        let mut receipt = valid.clone();
        change(&mut receipt);
        assert_eq!(receipt.validate_for(&request), Err(refusal.clone()));
    }
    request.1 = true;
    assert_eq!(
        valid.validate_for(&request),
        Err(WireValueError::Unavailable("fixture binding".into()))
    );
}
