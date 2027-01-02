use cma_notifications::rules::*;
use cma_notifications::service::{
    admin_preview_publication, admin_send_replay, assigned_position,
    confirm_retained_admin_preview, notification_write_admission, plan_admin_preview,
    plan_admin_publication, send_continuation, send_error, valid_admin_message, AdminAudience,
    AdminPreview, AdminPublicationInput, RecipientStanding, SendContinuation, SendError,
    SendObservation, StoreFailure, StoredAdminPreview,
};
use cma_notifications::store::notification_indexes;

#[test]
fn automatic_resource_copy_retains_exact_visibility_and_destination() {
    use cma_notifications::triggers::*;
    assert_eq!(automatic_copy_source("agent_approval_needed"), AutomaticCopySource::Agent);
    assert_eq!(automatic_copy_source("credit_used_up"), AutomaticCopySource::Usage);
    assert_eq!(automatic_copy_source("unknown"), AutomaticCopySource::Sandbox);
    assert!(!approval_copy_owned("reader", None));
    assert!(!approval_copy_owned("reader", Some(("other", false))));
    assert!(!approval_copy_owned("reader", Some(("reader", true))));
    assert!(approval_copy_owned("reader", Some(("reader", false))));
    assert!(approval_copy_matches(Some("requested"), &[Some("other"), None, Some("requested")]));
    assert!(approval_copy_matches(Some("requested"), &[Some("requested"), Some("other")]));
    assert!(!approval_copy_matches(None, &[Some("requested")]));
    assert!(!approval_copy_matches(Some("absent"), &[Some("requested")]));

    let observed = |status, version| Some(("reader", status, version));
    assert_eq!(sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", None), None);
    assert_eq!(sandbox_copy_snapshot("sandbox_paused", "other", "sbx", observed("paused", Some("v7"))), None);
    assert_eq!(sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", observed("active", Some("v7"))), None);
    assert_eq!(
        sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", observed("paused", Some("v7"))),
        Some((AutomaticKind::SandboxPaused, RetainedRuntime::Paused { version: "v7" }, "sbx")),
    );
    assert_eq!(
        sandbox_copy_snapshot("sandbox_runtime_update_finished", "reader", "sbx", observed("active", Some("v7"))),
        Some((AutomaticKind::RuntimeUpdateFinished, RetainedRuntime::Running { version: "v7" }, "sbx")),
    );
    assert_eq!(
        sandbox_copy_snapshot("sandbox_runtime_update_failed", "reader", "sbx", observed("paused", None)),
        Some((AutomaticKind::RuntimeUpdateFailed, RetainedRuntime::Unavailable, "sbx")),
    );
    assert_eq!(sandbox_copy_snapshot("sandbox_runtime_update_failed", "reader", "sbx", observed("retired", Some("v7"))), None);
}

#[test]
fn automatic_publication_retains_the_exact_pending_batch() {
    use cma_notifications::triggers::{pending_publication_requests, ApprovalChange::*};
    let changes = [
        Request("reset-away"), Reset, Request("z"), Request("gone"), Request("a"),
        Request("z"), Resolved("gone"), Other, Request("b"),
    ];
    let selected = pending_publication_requests(&changes);
    assert_eq!(selected, [("a", 4), ("b", 8), ("z", 5)]);
}

#[test]
fn admin_store_admission_preserves_refusal_order_and_limits() {
    use cma_notifications::service::{
        admit_send_capacity, authorize_admin_send, confirmed_send_audience,
        plan_authorized_admin_preview, send_audit_deadline,
    };

    let target = AdminAudience::Broadcast;
    assert_eq!(
        plan_authorized_admin_preview(false, &target, i64::MAX),
        Err(SendError::Forbidden)
    );
    assert_eq!(
        plan_authorized_admin_preview(true, &target, i64::MAX),
        Err(SendError::Invalid)
    );
    assert_eq!(
        plan_authorized_admin_preview(true, &target, 20)
            .unwrap()
            .expires_at_millis,
        620_000
    );
    assert_eq!(
        authorize_admin_send(false, &target, b"", ""),
        Err(SendError::Forbidden)
    );
    assert_eq!(
        authorize_admin_send(true, &target, b"", ""),
        Err(SendError::Invalid)
    );
    assert_eq!(
        authorize_admin_send(true, &target, b"key", "Message"),
        Ok(())
    );
    let expected = AudienceCount {
        audience: Audience::Broadcast(20),
        recipients: 2,
    };
    assert_eq!(
        confirmed_send_audience(expected, 2),
        Ok(Audience::Broadcast(20))
    );
    assert_eq!(
        confirmed_send_audience(expected, 0),
        Err(SendError::Reconfirm)
    );
    assert_eq!(
        confirmed_send_audience(
            AudienceCount {
                recipients: 0,
                ..expected
            },
            0
        ),
        Err(SendError::NoRecipients)
    );
    assert_eq!(admit_send_capacity(99), Ok(()));
    assert_eq!(admit_send_capacity(100), Err(SendError::Capacity));
    assert_eq!(send_audit_deadline(Some(99)), Ok(99));
    assert_eq!(send_audit_deadline(None), Err(SendError::Invalid));
}

#[tokio::test]
async fn admin_commit_preserves_the_driver_verdict() {
    use cma_kit_mongo::transactions::{commit_with, CommitFailure, CommitOperation};
    use cma_notifications::service::observe_send_commit;

    struct CommitReplies(std::vec::IntoIter<Result<(), CommitFailure<u8>>>);

    impl CommitOperation for CommitReplies {
        type Error = u8;

        async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
            self.0.next().expect("one reply per commit call")
        }
    }

    for (replies, expected) in [
        (vec![Ok(())], SendObservation::Committed(17)),
        (
            vec![Err(CommitFailure::Transient(1))],
            SendObservation::ConfirmedRetry,
        ),
        (
            vec![
                Err(CommitFailure::Unknown(2)),
                Err(CommitFailure::Transient(1)),
            ],
            SendObservation::UnknownCommit,
        ),
        (
            vec![Err(CommitFailure::Failed(3))],
            SendObservation::FailedCommit,
        ),
    ] {
        let mut operation = CommitReplies(replies.into_iter());
        assert_eq!(
            observe_send_commit(17, commit_with(&mut operation).await),
            expected
        );
        assert!(operation.0.as_slice().is_empty());
    }
}

#[test]
fn admin_send_and_preview_confirm_persisted_outcomes() {
    use cma_notifications::service::{
        confirm_admin_preview_write, confirm_admin_send, RetainedAdminSend,
    };

    let publication = plan_admin_publication(AdminPublicationInput::<u8> {
        item_id: "item-7",
        position: 1,
        actor: "admin",
        key: "send-7",
        audience: Audience::Direct("recipient"),
        text: "Message",
        link: None,
        payload: "request",
        created_at_millis: 1000,
    })
    .unwrap();
    let audit = RetainedAdminSend {
        actor: "admin",
        key: "send-7",
        payload: "request",
        item_id: "item-7",
        recipient: Some("recipient"),
        recorded_at_millis: 1000,
        expires_at_millis: 3_196_801_000,
    };
    assert_eq!(
        confirm_admin_send(&publication, Some("item-7"), Some(audit)),
        Ok("item-7")
    );
    assert_eq!(
        confirm_admin_send(&publication, Some("item-7"), None),
        Err(SendError::Corrupt)
    );
    assert_eq!(
        confirm_admin_send(&publication, Some("item-8"), Some(audit)),
        Err(SendError::Corrupt)
    );
    assert_eq!(
        confirm_admin_send(
            &publication,
            Some("item-7"),
            Some(RetainedAdminSend {
                recipient: None,
                ..audit
            })
        ),
        Err(SendError::Corrupt)
    );

    let target = AdminAudience::Broadcast;
    let plan = plan_admin_preview(&target, 30).unwrap();
    let publication = admin_preview_publication("preview-7".into(), plan, 2).unwrap();
    let stored = StoredAdminPreview {
        id: "preview-7",
        administrator: "admin",
        target: &target,
        cutoff: 30,
        recipients: 2,
        expires_at_millis: 630_000,
    };
    assert_eq!(
        confirm_admin_preview_write("admin", plan, publication.clone(), Some(stored)),
        Ok(AdminPreview {
            id: "preview-7".into(),
            recipients: 2,
            expires_at: 630
        })
    );
    assert_eq!(
        confirm_admin_preview_write("admin", plan, publication.clone(), None),
        Err(SendError::Corrupt)
    );
    assert_eq!(
        confirm_admin_preview_write(
            "admin",
            plan,
            publication,
            Some(StoredAdminPreview {
                recipients: 1,
                ..stored
            })
        ),
        Err(SendError::Corrupt)
    );
}

#[test]
fn withdrawal_uses_one_live_item_and_its_own_command_slot() {
    use cma_notifications::service::{
        admin_withdrawal_replay, committed_withdrawal, confirmed_withdrawal, plan_admin_withdrawal,
        plan_withdrawal_write, AdminWithdrawal, RetainedWithdrawal, RetainedWithdrawalItem,
    };

    assert_eq!(
        withdraw_key_fields("ada", "request"),
        ("withdraw", "ada", "request")
    );
    assert_eq!(
        send_key_fields("ada", "request"),
        ("send", "ada", "request")
    );
    let request = AdminWithdrawal {
        actor: "ada",
        key: "request",
        item: "first",
        now_millis: 55,
    };
    let bad_key = AdminWithdrawal {
        key: " ",
        ..request
    };
    assert_eq!(
        plan_admin_withdrawal(false, bad_key),
        Err(SendError::Forbidden)
    );
    assert_eq!(
        plan_admin_withdrawal(true, bad_key),
        Err(SendError::Invalid)
    );
    assert_eq!(plan_admin_withdrawal(true, request), Ok(Some(request)));
    assert_eq!(
        plan_admin_withdrawal(
            true,
            AdminWithdrawal {
                item: "inbox_sequence",
                ..request
            }
        ),
        Ok(None)
    );
    let record = RetainedWithdrawal {
        kind: "withdraw",
        actor: "ada",
        key: "request",
        payload: "first",
        item: "first",
        expires_at_millis: 56,
    };
    assert_eq!(
        admin_withdrawal_replay(request, Some(record)),
        Ok(Some("first"))
    );
    assert_eq!(
        admin_withdrawal_replay(
            AdminWithdrawal {
                item: "second",
                ..request
            },
            Some(record)
        ),
        Err(SendError::Conflict)
    );
    let after = AdminWithdrawal {
        now_millis: 56,
        ..request
    };
    assert_eq!(admin_withdrawal_replay(after, Some(record)), Ok(None));
    assert_eq!(
        admin_withdrawal_replay(
            after,
            Some(RetainedWithdrawal {
                kind: "send",
                ..record
            })
        ),
        Err(SendError::Corrupt)
    );
    assert_eq!(
        admin_withdrawal_replay(
            after,
            Some(RetainedWithdrawal {
                actor: "ben",
                ..record
            })
        ),
        Err(SendError::Corrupt)
    );
    assert_eq!(
        admin_withdrawal_replay(
            after,
            Some(RetainedWithdrawal {
                payload: "second",
                ..record
            })
        ),
        Err(SendError::Corrupt)
    );
    let item = RetainedWithdrawalItem {
        id: "first",
        expires_at_millis: 56,
        withdrawn: false,
    };
    let withdrawn = RetainedWithdrawalItem {
        withdrawn: true,
        ..item
    };
    let outcome = plan_withdrawal_write(request, Some(item)).unwrap().unwrap();
    assert_eq!(
        (
            outcome.item,
            outcome.mark_withdrawn,
            outcome.replay_expires_at_millis
        ),
        ("first", true, 3_196_800_055)
    );
    assert!(
        !plan_withdrawal_write(request, Some(withdrawn))
            .unwrap()
            .unwrap()
            .mark_withdrawn
    );
    assert_eq!(plan_withdrawal_write(after, Some(item)), Ok(None));
    assert_eq!(plan_withdrawal_write(request, None), Ok(None));
    assert_eq!(confirmed_withdrawal("first", Some(withdrawn)), Ok("first"));
    assert_eq!(
        confirmed_withdrawal("first", Some(item)),
        Err(SendError::Corrupt)
    );
    assert_eq!(confirmed_withdrawal("first", None), Err(SendError::Corrupt));
    assert_eq!(committed_withdrawal("first", true), Ok(Some("first")));
    assert_eq!(
        committed_withdrawal("first", false),
        Err(SendError::Unavailable)
    );
}

#[test]
fn admin_preview_reply_requires_commit_confirmation() {
    use cma_notifications::service::committed_admin_preview;
    let preview = AdminPreview {
        id: "preview".to_owned(),
        recipients: 7,
        expires_at: 620,
    };
    assert_eq!(
        committed_admin_preview(preview.clone(), true),
        Ok(preview.clone())
    );
    assert_eq!(
        committed_admin_preview(preview, false),
        Err(SendError::Unavailable)
    );
}

#[test]
fn admin_recount_preserves_the_confirmed_fence_and_audience() {
    use cma_notifications::service::{plan_confirmed_preview_recount, ConfirmedPreviewRecount};

    let direct = ConfirmedPreview {
        administrator: "ada",
        count: AudienceCount {
            audience: Audience::Direct("recipient"),
            recipients: 1,
        },
        expires_at: 40,
    };
    assert_eq!(
        plan_confirmed_preview_recount(direct),
        ConfirmedPreviewRecount {
            audience: Audience::Direct("recipient"),
            fence_recipient: Some("recipient"),
        }
    );
    let broadcast = ConfirmedPreview {
        count: AudienceCount {
            audience: Audience::Broadcast(20),
            recipients: 7,
        },
        ..direct
    };
    assert_eq!(
        plan_confirmed_preview_recount(broadcast),
        ConfirmedPreviewRecount {
            audience: Audience::Broadcast(20),
            fence_recipient: None,
        }
    );
}

#[test]
fn admin_recount_reconfirms_a_changed_count_before_refusing_an_empty_audience() {
    let confirmed = AudienceCount {
        audience: Audience::Broadcast(20),
        recipients: 7,
    };
    assert_eq!(
        evaluate_preview_recount(confirmed, 7),
        AdminSend::Insert {
            audience: Audience::Broadcast(20)
        }
    );
    assert_eq!(evaluate_preview_recount(confirmed, 0), AdminSend::Reconfirm);
    assert_eq!(evaluate_preview_recount(confirmed, 8), AdminSend::Reconfirm);
    let empty = AudienceCount {
        recipients: 0,
        ..confirmed
    };
    assert_eq!(evaluate_preview_recount(empty, 0), AdminSend::NoRecipients);
    assert_eq!(evaluate_preview_recount(empty, 7), AdminSend::Reconfirm);
}

#[test]
fn allocator_targets_the_shared_row_and_reads_the_new_position() {
    use cma_notifications::service::{plan_notification_position, NotificationPositionAllocation};
    assert_eq!(
        plan_notification_position(),
        NotificationPositionAllocation {
            row_id: "inbox_sequence",
            position_field: "position",
            increment: 1,
            upsert: true,
            return_post_image: true,
        }
    );
}

#[test]
fn admin_publication_preserves_fields_and_distinguishes_expiry_failures() {
    let input = AdminPublicationInput {
        item_id: "item",
        position: 29,
        actor: "ada",
        key: "key",
        audience: Audience::Direct("recipient"),
        text: "message",
        link: Some(&17u64),
        payload: "canonical",
        created_at_millis: 1000,
    };
    let plan = plan_admin_publication(input).unwrap();
    assert_eq!(plan.input, input);
    assert_eq!(plan.recipient, Some("recipient"));
    assert_eq!(plan.item_expires_at_millis, 2_592_001_000);
    assert_eq!(plan.command_expires_at_millis, Some(3_196_801_000));
    let plan = plan_admin_publication(AdminPublicationInput {
        audience: Audience::Broadcast(30),
        created_at_millis: i64::MAX - 2_592_000_000,
        ..input
    })
    .unwrap();
    assert_eq!(plan.recipient, None);
    assert_eq!(plan.item_expires_at_millis, i64::MAX);
    assert_eq!(plan.command_expires_at_millis, None);
    assert_eq!(
        plan_admin_publication(AdminPublicationInput {
            created_at_millis: i64::MAX - 2_592_000_000 + 1,
            ..input
        }),
        Err(SendError::Invalid)
    );
}

#[test]
fn admin_capacity_scan_uses_the_exact_live_population() {
    assert_eq!(
        send_capacity_scan(Audience::Direct("ada"), 11),
        SendCapacityScan {
            kind: "direct",
            recipient: Some("ada"),
            expires_after_millis: 11,
            withdrawn: false,
            limit: 100,
        }
    );
    assert_eq!(
        send_capacity_scan(Audience::Broadcast(30), 42),
        SendCapacityScan {
            kind: "broadcast",
            recipient: None,
            expires_after_millis: 42,
            withdrawn: false,
            limit: 100,
        }
    );
}

#[test]
fn retained_admin_preview_checks_exact_id_and_signed_count() {
    let target = AdminAudience::Broadcast;
    let row = StoredAdminPreview {
        id: "new",
        administrator: "ada",
        target: &target,
        cutoff: 20,
        recipients: 7,
        expires_at_millis: 40_999,
    };
    assert_eq!(
        confirm_retained_admin_preview("ada", "new", AdminTarget::Broadcast, Some(row), 39),
        Ok(ConfirmedPreview {
            administrator: "ada",
            count: AudienceCount {
                audience: Audience::Broadcast(20),
                recipients: 7,
            },
            expires_at: 40,
        })
    );
    let corrupt = StoredAdminPreview {
        recipients: -1,
        ..row
    };
    for (administrator, preview_id, requested, retained, now, error) in [
        (
            "ada",
            "new",
            AdminTarget::Broadcast,
            None,
            39,
            SendError::Reconfirm,
        ),
        (
            "ada",
            "old",
            AdminTarget::Broadcast,
            Some(row),
            39,
            SendError::Reconfirm,
        ),
        (
            "ben",
            "new",
            AdminTarget::Broadcast,
            Some(row),
            39,
            SendError::Reconfirm,
        ),
        (
            "ada",
            "new",
            AdminTarget::Direct("recipient"),
            Some(row),
            39,
            SendError::Reconfirm,
        ),
        (
            "ada",
            "new",
            AdminTarget::Broadcast,
            Some(row),
            40,
            SendError::Reconfirm,
        ),
        (
            "ada",
            "new",
            AdminTarget::Broadcast,
            Some(corrupt),
            40,
            SendError::Corrupt,
        ),
        (
            "ada",
            "old",
            AdminTarget::Broadcast,
            Some(corrupt),
            40,
            SendError::Reconfirm,
        ),
    ] {
        assert_eq!(
            confirm_retained_admin_preview(administrator, preview_id, requested, retained, now),
            Err(error)
        );
    }
}

#[test]
fn admin_preview_limits_target_and_time_before_counting() {
    let direct = AdminAudience::Direct("ada".into());
    let plan = plan_admin_preview(&direct, 20).unwrap();
    assert_eq!(plan.target, &direct);
    assert_eq!(plan.audience, Audience::Direct("ada"));
    assert_eq!((plan.cutoff, plan.expires_at_millis), (20, 620_000));
    let broadcast = AdminAudience::Broadcast;
    let plan = plan_admin_preview(&broadcast, -601).unwrap();
    assert_eq!(plan.audience, Audience::Broadcast(-601));
    assert_eq!((plan.cutoff, plan.expires_at_millis), (-601, -1_000));
    let empty = AdminAudience::Direct(String::new());
    assert_eq!(plan_admin_preview(&empty, 20), Err(SendError::Invalid));
    assert_eq!(
        plan_admin_preview(&broadcast, i64::MAX),
        Err(SendError::Invalid)
    );
}

#[test]
fn admin_preview_reply_matches_persisted_count_and_expiry() {
    let plan = plan_admin_preview(&AdminAudience::Broadcast, -601).unwrap();
    for recipients in [0, 7, i64::MAX as u64] {
        let publication =
            admin_preview_publication("preview".to_owned(), plan, recipients).unwrap();
        assert_eq!(
            publication.reply,
            AdminPreview {
                id: "preview".to_owned(),
                recipients,
                expires_at: -1,
            }
        );
        assert_eq!(publication.stored_recipients, recipients as i64);
        assert_eq!(publication.expires_at_millis, -1_000);
    }
    assert_eq!(
        admin_preview_publication("preview".to_owned(), plan, i64::MAX as u64 + 1),
        Err(SendError::Corrupt)
    );
}

#[test]
fn write_admission_preserves_account_standing_and_driver_error() {
    assert!(notification_write_admission::<()>(Ok(RecipientStanding::Clear)).is_ok());
    assert!(matches!(
        notification_write_admission::<()>(Ok(RecipientStanding::Erasing)),
        Err(StoreFailure::Domain(SendError::Forbidden))
    ));
    assert!(matches!(
        notification_write_admission(Err(17)),
        Err(StoreFailure::Driver(17))
    ));
}

#[test]
fn allocator_receipt_returns_exact_position_or_corrupt() {
    assert_eq!(assigned_position(Some(1)), Ok(1));
    assert_eq!(assigned_position(Some(i64::MAX)), Ok(i64::MAX));
    assert_eq!(assigned_position(None), Err(SendError::Corrupt));
}

#[test]
fn admin_send_replay_requires_the_exact_slot_before_expiry() {
    let retained = Some(CommandRecord {
        identity: CommandIdentity {
            actor: "ada",
            operation: CommandOperation::Send,
            key: "key",
        },
        payload: "body",
        item_id: "item-7",
        expires_at: 40,
    });
    for (actor, key, payload, now, expected) in [
        ("ada", "key", "body", 39, Ok(Some("item-7"))),
        ("ada", "key", "changed", 39, Err(SendError::Conflict)),
        ("ada", "key", "changed", 40, Ok(None)),
        ("ben", "key", "changed", 40, Err(SendError::Corrupt)),
        ("ada", "other", "body", 39, Err(SendError::Corrupt)),
    ] {
        assert_eq!(
            admin_send_replay(actor, key, payload, retained, now),
            expected
        );
    }
    assert_eq!(admin_send_replay("ada", "key", "body", None, 39), Ok(None));
}

#[test]
fn send_continuation_keeps_confirmed_retry_and_commit_separate() {
    for attempt in 0..4 {
        assert_eq!(
            send_continuation(attempt, SendObservation::<&str>::ConfirmedRetry),
            SendContinuation::Retry(attempt + 1)
        );
    }
    for (attempt, observed) in [
        (4, SendObservation::ConfirmedRetry),
        (usize::MAX, SendObservation::ConfirmedRetry),
        (0, SendObservation::UnknownCommit),
        (0, SendObservation::FailedCommit),
        (0, SendObservation::FailedBody),
    ] {
        assert_eq!(
            send_continuation::<&str>(attempt, observed),
            SendContinuation::Refused(SendError::Unavailable)
        );
    }
    assert_eq!(
        send_continuation::<&str>(0, SendObservation::DomainRefusal(SendError::Conflict)),
        SendContinuation::Refused(SendError::Conflict)
    );
    assert_eq!(
        send_continuation(4, SendObservation::Committed("item-7")),
        SendContinuation::Complete("item-7")
    );
}

#[test]
fn notification_schema_uses_either_switch() {
    use cma_notifications::rules::notification_schema_requirement;

    for automatic in [None, Some(false), Some(true)] {
        assert_eq!(notification_schema_requirement(true, automatic), Some(true));
        assert_eq!(notification_schema_requirement(false, automatic), automatic);
    }
}

#[test]
fn notification_indexes_bind_exact_collections_and_order() {
    let [(items, item_indexes), (commands, command_indexes), ..] = notification_indexes();
    assert_eq!(
        (items, commands),
        ("notifications", "notification_commands")
    );

    let expected_items: &[&[(&str, i32)]] = &[
        &[("expires_at", 1)],
        &[
            ("audience.kind", 1),
            ("audience.value", 1),
            ("position", -1),
        ],
        &[("sender", 1)],
        &[("recipient", 1), ("personal_number", 1)],
        &[("commit_order", -1), ("inbox_id", -1)],
    ];
    let expected_commands: &[&[(&str, i32)]] =
        &[&[("expires_at", 1)], &[("actor", 1)], &[("recipient", 1)]];

    for (indexes, expected) in [
        (item_indexes, expected_items),
        (command_indexes, expected_commands),
    ] {
        assert_eq!(indexes.len(), expected.len());
        for (position, (index, fields)) in indexes.iter().zip(expected).enumerate() {
            let actual: Vec<_> = index
                .keys
                .iter()
                .map(|(field, direction)| (field.as_str(), direction.as_i32().unwrap()))
                .collect();
            assert_eq!(actual.as_slice(), *fields);
            let ttl = index
                .options
                .as_ref()
                .and_then(|options| options.expire_after);
            assert_eq!(ttl, (position == 0).then_some(std::time::Duration::ZERO));
        }
    }
}

#[test]
fn notification_indexes_separate_receipts_by_channel_and_credential_class() {
    let [.., (state, state_indexes), (receipts, receipt_indexes)] = notification_indexes();
    assert_eq!(state, "notification_user_state");
    assert_eq!(receipts, "notification_receipts");
    let [marks, personal, marks_expiry] = state_indexes.as_slice() else {
        panic!("expected sparse read lookup and TTL indexes");
    };
    assert_eq!(
        marks.keys,
        mongodb::bson::doc! {"subject": 1, "position": 1}
    );
    assert_eq!(personal.keys, mongodb::bson::doc! {"subject": 1, "personal_number": 1});
    assert_eq!(marks_expiry.keys, mongodb::bson::doc! {"expires_at": 1});
    assert_eq!(
        marks_expiry.options.as_ref().unwrap().expire_after,
        Some(std::time::Duration::ZERO)
    );
    let [receipt_identity, receipt_expiry] = receipt_indexes.as_slice() else {
        panic!("expected the receipt identity and TTL indexes");
    };
    let fields: Vec<_> = receipt_identity
        .keys
        .iter()
        .map(|(field, direction)| (field.as_str(), direction.as_i32().unwrap()))
        .collect();
    assert_eq!(
        fields,
        [
            ("recipient", 1),
            ("cause", 1),
            ("channel", 1),
            ("credential_class", 1)
        ]
    );
    let options = receipt_identity.options.as_ref().unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(options.expire_after, None);
    assert_eq!(receipt_expiry.keys, mongodb::bson::doc! {"expires_at": 1});
    assert_eq!(
        receipt_expiry.options.as_ref().unwrap().expire_after,
        Some(std::time::Duration::ZERO)
    );
}

#[test]
fn presentation_write_is_bound_to_the_visible_item_and_presenter() {
    assert_eq!(
        retained_item_audience("direct", Some("ada"), None),
        Some(Audience::Direct("ada"))
    );
    assert_eq!(
        retained_item_audience("broadcast", None, Some(40)),
        Some(Audience::Broadcast(40))
    );
    assert_eq!(
        retained_item_audience("broadcast", Some("ada"), Some(40)),
        None
    );
    let item = Visibility {
        audience: Audience::Direct("ada"),
        withdrawn: false,
        expires_at: 90,
    };
    let browser = CredentialClass::PersonBrowser;
    assert_eq!(
        plan_admin_presentation_write(item, "item-1", "item-1", "ada", None, 55, browser),
        Some(AdminPresentationWrite {
            recipient: "ada",
            cause: "item-1",
            channel: "in_app",
            credential_class: "person_browser",
            fence_field: "presentation_fence",
            fence_withdrawn: false,
            receipt_upsert: true,
            receipt_return_after: true,
            first_at_millis: 55,
            expires_at_millis: 90,
        })
    );
    assert_eq!(
        plan_admin_presentation_write(
            item,
            "item-1",
            "item-1",
            "ada",
            None,
            54,
            CredentialClass::Key
        )
        .unwrap()
        .credential_class,
        "key"
    );
    assert!(
        plan_admin_presentation_write(item, "item-1", "wrong", "ada", None, 55, browser).is_none()
    );
    assert!(
        plan_admin_presentation_write(item, "item-1", "item-1", "ben", None, 55, browser).is_none()
    );
    assert!(
        plan_admin_presentation_write(item, "item-1", "item-1", "ada", None, 90, browser).is_none()
    );
    let withdrawn = Visibility {
        withdrawn: true,
        ..item
    };
    assert!(
        plan_admin_presentation_write(withdrawn, "item-1", "item-1", "ada", None, 55, browser)
            .is_none()
    );
    assert_eq!(
        cma_notifications::service::committed_presentation(55, true),
        Ok(Some(55))
    );
    assert_eq!(
        cma_notifications::service::committed_presentation(55, false),
        Err(SendError::Unavailable)
    );
}

#[test]
fn presentation_plan_dispatches_observed_steps() {
    use cma_notifications::service::{
        plan_presentation_completion, plan_presentation_receipt, presentation_claim,
        presentation_item_id, retained_presentation_time, PresentationCompletion,
        PresentationReceipt,
    };

    assert_eq!(presentation_item_id("ntf_example"), Some("ntf_example"));
    assert_eq!(presentation_item_id("inbox_sequence"), None);
    let direct = Visibility {
        audience: Audience::Direct("ada"),
        withdrawn: false,
        expires_at: 90,
    };
    let broadcast = Visibility {
        audience: Audience::Broadcast(40),
        ..direct
    };
    let withdrawn = Visibility {
        withdrawn: true,
        ..broadcast
    };
    assert_eq!(presentation_registration(direct, &7, 55), None);
    assert_eq!(presentation_registration(broadcast, &7, 89), Some(&7));
    assert_eq!(presentation_registration(broadcast, &7, 90), None);
    assert_eq!(presentation_registration(withdrawn, &7, 55), None);
    let write = || {
        plan_admin_presentation_write(
            Visibility {
                audience: Audience::Direct("ada"),
                withdrawn: false,
                expires_at: 90,
            },
            "item-1",
            "item-1",
            "ada",
            None,
            55,
            CredentialClass::Key,
        )
        .unwrap()
    };
    assert!(matches!(
        plan_presentation_receipt(Some(40), write()),
        PresentationReceipt::Retain(40)
    ));
    assert!(matches!(
        plan_presentation_receipt::<i64>(None, write()),
        PresentationReceipt::Claim(plan) if plan.cause == "item-1" && plan.first_at_millis == 55
    ));
    assert_eq!(presentation_claim(0), Ok(false));
    assert_eq!(presentation_claim(1), Ok(true));
    assert_eq!(presentation_claim(2), Err(SendError::Corrupt));
    assert_eq!(retained_presentation_time(Some(40)), Ok(Some(40)));
    assert_eq!(retained_presentation_time(None), Err(SendError::Corrupt));
    assert_eq!(
        plan_presentation_completion::<u8>(Ok(Some(40))),
        PresentationCompletion::Commit(40)
    );
    assert_eq!(
        plan_presentation_completion::<u8>(Ok(None)),
        PresentationCompletion::Abort(Ok(None))
    );
    assert_eq!(
        plan_presentation_completion::<u8>(Err(StoreFailure::Domain(SendError::Forbidden))),
        PresentationCompletion::Abort(Err(SendError::Forbidden))
    );
    assert_eq!(
        plan_presentation_completion(Err(StoreFailure::Driver(7_u8))),
        PresentationCompletion::Abort(Err(SendError::Unavailable))
    );
}

#[test]
fn admin_message_checks_all_three_inputs() {
    let direct = AdminAudience::Direct("ada".into());
    let empty = AdminAudience::Direct(String::new());
    let oversized = AdminAudience::Direct("a".repeat(256));
    assert!(valid_admin_message(&direct, b"request", "Hello"));
    assert!(valid_admin_message(
        &AdminAudience::Broadcast,
        b"request",
        "Hello"
    ));
    assert!(!valid_admin_message(&empty, b"request", "Hello"));
    assert!(!valid_admin_message(&oversized, b"request", "Hello"));
    assert!(!valid_admin_message(&direct, b"", "Hello"));
    assert!(!valid_admin_message(&direct, b"request", " "));
}

#[test]
fn admin_audience_keeps_the_recipient_and_exact_cutoff() {
    let direct = AdminAudience::Direct("ada".into());
    let broadcast = AdminAudience::Broadcast;

    assert_eq!(direct.target(), AdminTarget::Direct("ada"));
    assert_eq!(direct.at(20), Audience::Direct("ada"));
    assert_eq!(broadcast.target(), AdminTarget::Broadcast);
    assert_eq!(broadcast.at(20), Audience::Broadcast(20));
}

#[test]
fn admin_audience_wire_preserves_tags_and_rejects_mismatches() {
    let direct = AdminAudience::Direct("ada".into());
    let broadcast = AdminAudience::Broadcast;
    let direct_wire = serde_json::json!({"kind":"direct", "recipient":"ada"});
    let broadcast_wire = serde_json::json!({"kind":"broadcast"});
    assert_eq!(serde_json::to_value(&direct).unwrap(), direct_wire);
    assert_eq!(serde_json::to_value(&broadcast).unwrap(), broadcast_wire);
    assert_eq!(
        serde_json::from_value::<AdminAudience>(direct_wire).unwrap(),
        direct
    );
    assert_eq!(
        serde_json::from_value::<AdminAudience>(broadcast_wire).unwrap(),
        broadcast
    );
    for invalid in [
        serde_json::json!({"kind":"direct"}),
        serde_json::json!({"kind":"broadcast", "recipient":"ada"}),
        serde_json::json!({"kind":"other"}),
    ] {
        assert!(serde_json::from_value::<AdminAudience>(invalid).is_err());
    }
}

#[test]
fn store_failure_preserves_domain_errors_and_maps_driver_failure() {
    for error in [
        SendError::Forbidden,
        SendError::Invalid,
        SendError::Reconfirm,
        SendError::NoRecipients,
        SendError::Conflict,
        SendError::Capacity,
        SendError::Unavailable,
        SendError::Corrupt,
    ] {
        assert_eq!(send_error(StoreFailure::<()>::Domain(error)), error);
    }
    assert_eq!(
        send_error(StoreFailure::Driver("wire timeout")),
        SendError::Unavailable
    );
}

#[test]
fn audience_cutoff_checks_the_same_subject() {
    let own = Registration {
        subject: "ada",
        first_seen_at: 20,
    };
    let later = Registration {
        subject: "ada",
        first_seen_at: 21,
    };
    let foreign = Registration {
        subject: "ben",
        first_seen_at: 19,
    };
    assert!(audience_includes(Audience::Broadcast(20), "ada", Some(own)));
    assert!(!audience_includes(
        Audience::Broadcast(20),
        "ada",
        Some(later)
    ));
    assert!(!audience_includes(
        Audience::Broadcast(20),
        "ada",
        Some(foreign)
    ));
    assert!(!audience_includes(Audience::Broadcast(20), "ada", None));
    assert!(audience_includes(Audience::Direct("ada"), "ada", None));
}

#[test]
fn visibility_stops_at_expiry_or_withdrawal() {
    let row = Visibility {
        audience: Audience::Direct("ada"),
        withdrawn: false,
        expires_at: 40,
    };
    assert!(visible(row, "ada", None, 39));
    assert!(!visible(row, "ada", None, 40));
    assert!(!visible(row, "ben", None, 39));
    assert!(!visible(
        Visibility {
            withdrawn: true,
            ..row
        },
        "ada",
        None,
        39
    ));
}

#[test]
fn either_read_mark_covers_a_notification() {
    assert!(!is_unread(10, 10, false));
    assert!(!is_unread(12, 10, true));
    assert!(is_unread(11, 10, false));
}

#[test]
fn read_all_preserves_later_arrivals() {
    let watermark = |subject, position| InboxWatermark { subject, position };
    assert_eq!(
        advance_read_through("ada", 8, watermark("ada", 10), 13),
        Some(10)
    );
    assert_eq!(
        advance_read_through("ada", 10, watermark("ada", 8), 13),
        Some(10)
    );
    assert_eq!(
        advance_read_through("ada", 10, watermark("ada", 14), 13),
        None
    );
    assert_eq!(
        advance_read_through("ada", 10, watermark("ben", 12), 13),
        None
    );
    assert!(is_unread(11, 10, false));
}

#[test]
fn browser_receipt_survives_an_earlier_key_acknowledgement() {
    let item = Visibility {
        audience: Audience::Direct("ada"),
        withdrawn: false,
        expires_at: 90,
    };
    let none = PresentationTimes {
        browser: None,
        key: None,
    };
    let key = CredentialClass::Key;
    let browser = CredentialClass::PersonBrowser;
    assert_eq!(
        plan_presentation(item, "ada", None, 42, key, none),
        Presentation::Record { class: key, at: 42 }
    );
    let key_only = PresentationTimes {
        browser: None,
        key: Some(42),
    };
    assert_eq!(
        plan_presentation(item, "ada", None, 55, browser, key_only),
        Presentation::Record {
            class: browser,
            at: 55
        }
    );
    let both = PresentationTimes {
        browser: Some(55),
        key: Some(42),
    };
    assert_eq!(
        plan_presentation(item, "ada", None, 80, browser, both),
        Presentation::Retain(55)
    );
    assert_eq!(
        plan_presentation(item, "ada", None, 90, browser, both),
        Presentation::Missing
    );
}

#[test]
fn admin_broadcast_requires_current_confirmation() {
    let count = AudienceCount {
        audience: Audience::Broadcast(20),
        recipients: 8,
    };
    let preview = Some(ConfirmedPreview {
        administrator: "ada",
        count,
        expires_at: 30,
    });
    let target = AdminTarget::Broadcast;
    assert_eq!(
        plan_admin_send(false, "ada", target, count, preview, 29),
        AdminSend::Forbidden
    );
    assert_eq!(
        plan_admin_send(true, "ada", target, count, preview, 30),
        AdminSend::Reconfirm
    );
    assert_eq!(
        plan_admin_send(true, "ben", target, count, preview, 29),
        AdminSend::Reconfirm
    );
    assert_eq!(
        plan_admin_send(true, "ada", AdminTarget::Direct("ben"), count, preview, 29),
        AdminSend::Reconfirm
    );
    assert_eq!(
        plan_admin_send(
            true,
            "ada",
            target,
            AudienceCount {
                recipients: 9,
                ..count
            },
            preview,
            29
        ),
        AdminSend::Reconfirm
    );
    assert_eq!(
        plan_admin_send(true, "ada", target, count, preview, 29),
        AdminSend::Insert {
            audience: Audience::Broadcast(20)
        }
    );
    let empty = AudienceCount {
        recipients: 0,
        ..count
    };
    let empty_preview = Some(ConfirmedPreview {
        administrator: "ada",
        count: empty,
        expires_at: 30,
    });
    assert_eq!(
        plan_admin_send(true, "ada", target, empty, empty_preview, 29),
        AdminSend::NoRecipients
    );
}

#[test]
fn committed_events_keep_source_identity_and_respect_mutes() {
    let active = CommittedEvent::AgentTurnFinished {
        agent: "agt_a",
        position: 7,
        owner_away: false,
    };
    let unattended = CommittedEvent::AgentTurnFailed {
        agent: "agt_a",
        position: 8,
        owner_away: true,
    };
    let failed = CommittedEvent::SandboxFailed {
        sandbox: "sbx_b",
        position: 7,
    };
    assert_eq!(project_committed_event(active, "ada", false), None);
    assert_eq!(project_committed_event(unattended, "ada", true), None);
    assert_eq!(
        project_committed_event(unattended, "ada", false),
        Some(EventDelivery {
            recipient: "ada",
            event: unattended
        })
    );
    assert_eq!(
        project_committed_event(failed, "ben", false),
        Some(EventDelivery {
            recipient: "ben",
            event: failed
        })
    );
}

#[test]
fn command_replay_returns_original_and_binds_payload() {
    let identity = CommandIdentity {
        actor: "ada",
        operation: CommandOperation::Send,
        key: "k1",
    };
    let record = Some(CommandRecord {
        identity,
        payload: "original",
        item_id: "n7",
        expires_at: 40,
    });
    assert_eq!(
        resolve_command_replay(identity, "original", record, 39),
        CommandReplay::Original("n7")
    );
    assert_eq!(
        resolve_command_replay(identity, "changed", record, 39),
        CommandReplay::Conflict
    );
    assert_eq!(
        resolve_command_replay(identity, "original", record, 40),
        CommandReplay::Fresh
    );
    let withdraw = CommandIdentity {
        operation: CommandOperation::Withdraw,
        ..identity
    };
    assert_eq!(
        resolve_command_replay(withdraw, "original", record, 39),
        CommandReplay::Fresh
    );
}

#[test]
fn retained_send_keeps_exact_fields_and_floors_expiry() {
    for (millis, seconds) in [
        (i64::MIN, -9_223_372_036_854_776),
        (-1001, -2),
        (-1000, -1),
        (-1, -1),
        (0, 0),
        (999, 0),
        (1000, 1),
        (i64::MAX, 9_223_372_036_854_775),
    ] {
        let record = retained_send("ada", "key-a", "payload-a", "item-a", millis);
        assert_eq!(
            record,
            CommandRecord {
                identity: CommandIdentity {
                    actor: "ada",
                    operation: CommandOperation::Send,
                    key: "key-a",
                },
                payload: "payload-a",
                item_id: "item-a",
                expires_at: seconds,
            }
        );
    }
}

#[test]
fn preview_counts_only_a_current_matching_audience() {
    let count = AudienceCount {
        audience: Audience::Broadcast(20),
        recipients: 8,
    };
    let preview = ConfirmedPreview {
        administrator: "ada",
        count,
        expires_at: 30,
    };
    assert_eq!(
        preview_audience("ada", AdminTarget::Broadcast, preview, 29),
        Some(Audience::Broadcast(20))
    );
    assert_eq!(
        preview_audience("ben", AdminTarget::Broadcast, preview, 29),
        None
    );
    assert_eq!(
        preview_audience("ada", AdminTarget::Broadcast, preview, 30),
        None
    );
    assert_eq!(
        preview_audience("ada", AdminTarget::Direct("ben"), preview, 29),
        None
    );
}

#[test]
fn admin_send_capacity_stops_at_the_limit() {
    assert!(has_send_capacity(99));
    assert!(!has_send_capacity(100));
    assert!(!has_send_capacity(u64::MAX));
}

#[test]
fn direct_subject_has_a_utf8_byte_bound() {
    assert!(!valid_direct_subject(""));
    assert!(valid_direct_subject(&("é".repeat(127) + "a")));
    assert!(!valid_direct_subject(&"é".repeat(128)));
}

#[test]
fn command_keys_require_bounded_visible_ascii() {
    assert!(valid_send_key(&[b'!'; 128]));
    assert!(valid_send_key(b"~"));
    assert!(!valid_send_key(&[b'!'; 129]));
    assert!(!valid_send_key(b" "));
    assert!(!valid_send_key(b""));
}

#[test]
fn message_text_requires_content_and_bounds_utf8_bytes() {
    assert!(valid_message_text(&"é".repeat(1024)));
    assert!(valid_message_text("line one\nline two"));
    assert!(!valid_message_text(&"é".repeat(1025)));
    assert!(!valid_message_text(" \n\u{2003}"));
    assert!(!valid_message_text("x\0"));
}

#[test]
fn expiry_preserves_milliseconds_and_rejects_overflow() {
    assert_eq!(expiry_millis(9, 6), Some(15_000));
    assert_eq!(expiry_millis(i64::MAX, 1), None);
    assert_eq!(expiry_millis(i64::MIN, -1), None);
    assert_eq!(expiry_millis(-5, 3), Some(-2_000));
}

#[test]
fn admin_command_fields_preserve_audience_and_request_identity() {
    assert_eq!(preview_key_fields("admin"), ("preview", "admin"));
    assert_eq!(
        send_key_fields("admin", "send-7"),
        ("send", "admin", "send-7")
    );
    assert_eq!(
        audience_storage_fields(Audience::Direct("recipient")),
        ("direct", Audience::Direct("recipient"))
    );
    assert_eq!(
        audience_storage_fields(Audience::Broadcast(41)),
        ("broadcast", Audience::Broadcast(41))
    );
}

#[test]
fn automatic_notices_preserve_the_cause_and_destination() {
    use cma_notifications::triggers::*;

    for (origin, action) in [
        (PauseOrigin::Inactivity, Some(AutomaticAction::Resume)),
        (PauseOrigin::Credit, Some(AutomaticAction::AddCredit)),
        (PauseOrigin::Manual, None),
        (PauseOrigin::Other, None),
    ] {
        assert_eq!(
            plan_automatic_notice(AutomaticTrigger::SandboxPaused {
                sandbox: "s1",
                operation: "p3",
                origin,
            }),
            action.map(|action| AutomaticNotice {
                cause: AutomaticCause::Pause {
                    sandbox: "s1",
                    operation: "p3"
                },
                destination: AutomaticDestination::Sandbox("s1"),
                kind: AutomaticKind::SandboxPaused,
                action,
            })
        );
    }
    for (number, kind) in [
        (ReminderNumber::First, AutomaticKind::FirstReminder),
        (ReminderNumber::Second, AutomaticKind::SecondReminder),
    ] {
        assert_eq!(
            plan_automatic_notice(AutomaticTrigger::PauseReminder {
                sandbox: "s1",
                cycle: 5,
                number
            }),
            Some(AutomaticNotice {
                cause: AutomaticCause::Reminder {
                    sandbox: "s1",
                    cycle: 5,
                    number
                },
                destination: AutomaticDestination::Sandbox("s1"),
                kind,
                action: AutomaticAction::Resume,
            })
        );
    }
    let update = AutomaticCause::RuntimeUpdate {
        sandbox: "s1",
        operation: "change",
    };
    assert_eq!(
        plan_automatic_notice(AutomaticTrigger::RuntimeUpdateFailed {
            sandbox: "s1",
            operation: "change"
        }),
        Some(AutomaticNotice {
            cause: update,
            destination: AutomaticDestination::Sandbox("s1"),
            kind: AutomaticKind::RuntimeUpdateFailed,
            action: AutomaticAction::ReviewFailedUpdate
        })
    );
    assert_eq!(
        plan_automatic_notice(AutomaticTrigger::RuntimeUpdateFinished {
            sandbox: "s1",
            operation: "change"
        }),
        Some(AutomaticNotice {
            cause: update,
            destination: AutomaticDestination::Sandbox("s1"),
            kind: AutomaticKind::RuntimeUpdateFinished,
            action: AutomaticAction::OpenUpdatedSandbox,
        })
    );
    assert_eq!(
        plan_automatic_notice(AutomaticTrigger::AgentApproval {
            agent: "a1",
            request: "r1"
        }),
        Some(AutomaticNotice {
            cause: AutomaticCause::Approval {
                agent: "a1",
                request: "r1"
            },
            destination: AutomaticDestination::Agent("a1"),
            kind: AutomaticKind::AgentApprovalNeeded,
            action: AutomaticAction::ReviewApproval,
        })
    );
    assert_eq!(
        plan_automatic_notice(AutomaticTrigger::CreditUsedUp {
            issuer: "issuer",
            service: "cma",
            episode: "e1"
        }),
        Some(AutomaticNotice {
            cause: AutomaticCause::ExhaustedCredit {
                issuer: "issuer",
                service: "cma",
                episode: "e1"
            },
            destination: AutomaticDestination::Usage,
            kind: AutomaticKind::CreditUsedUp,
            action: AutomaticAction::AddCredit,
        })
    );
}

#[test]
fn automatic_notices_require_the_exact_actionable_owner_and_cause() {
    use cma_notifications::triggers::*;

    let trigger = AutomaticTrigger::AgentApproval {
        agent: "a1",
        request: "r1",
    };
    let notice = plan_automatic_notice(trigger).unwrap();
    let evidence = AvailableAction {
        subject: "owner",
        cause: AutomaticCause::Approval {
            agent: "a1",
            request: "r1",
        },
        action: AutomaticAction::ReviewApproval,
    };
    assert_eq!(
        prepare_automatic_notice("owner", trigger, Some(evidence)),
        Some(("owner", notice))
    );
    assert_eq!(
        prepare_automatic_notice("other", trigger, Some(evidence)),
        None
    );
    assert_eq!(prepare_automatic_notice("owner", trigger, None), None);
    for cause in [
        AutomaticCause::Approval {
            agent: "a2",
            request: "r1",
        },
        AutomaticCause::Approval {
            agent: "a1",
            request: "r2",
        },
        AutomaticCause::RuntimeUpdate {
            sandbox: "a1",
            operation: "r1",
        },
    ] {
        assert_eq!(
            prepare_automatic_notice(
                "owner",
                trigger,
                Some(AvailableAction { cause, ..evidence })
            ),
            None
        );
    }
    assert_eq!(
        prepare_automatic_notice(
            "owner",
            trigger,
            Some(AvailableAction {
                action: AutomaticAction::Resume,
                ..evidence
            })
        ),
        None
    );
}

#[test]
fn credit_notice_staging_accepts_configured_bounds_and_requires_a_write() {
    use cma_notifications::triggers::*;

    let short = "a".repeat(255);
    let edge = "é".repeat(128);
    let long = format!("{edge}a");
    for (issuer, service, valid) in [
        (short.as_str(), edge.as_str(), true),
        (edge.as_str(), short.as_str(), true),
        (long.as_str(), short.as_str(), false),
        (short.as_str(), long.as_str(), false),
        ("", short.as_str(), false),
        (short.as_str(), "", false),
    ] {
        assert_eq!(credit_notice_identities_valid(issuer, service), valid);
        let trigger = AutomaticTrigger::CreditUsedUp { issuer, service, episode: "1" };
        let evidence = AvailableAction {
            subject: "payer",
            cause: AutomaticCause::ExhaustedCredit { issuer, service, episode: "1" },
            action: AutomaticAction::AddCredit,
        };
        let stage = plan_automatic_stage("payer", trigger, Some(evidence));
        if valid {
            assert_eq!(
                stage,
                Ok(Some(AutomaticUpsert {
                    key: AutomaticKey {
                        kind: "credit_used_up",
                        object: issuer,
                        cause: CauseIdentity::BillingEpisode { owner: "payer", service, id: "1" },
                    },
                    recipient: "payer",
                    upsert: true,
                    insert_only: "$setOnInsert",
                }))
            );
        } else {
            assert_eq!(stage, Err(MissingCreditNoticePlan));
        }
        assert_eq!(plan_automatic_stage("payer", trigger, None), Err(MissingCreditNoticePlan));
    }
    let approval = AutomaticTrigger::AgentApproval { agent: "a1", request: "r1" };
    assert_eq!(plan_automatic_stage("payer", approval, None), Ok(None));
}

#[test]
fn automatic_upsert_is_insert_only_and_scoped_to_the_cause() {
    use cma_notifications::triggers::*;
    let trigger = AutomaticTrigger::AgentApproval {
        agent: "a1",
        request: "r1",
    };
    let action = AvailableAction {
        subject: "owner",
        cause: AutomaticCause::Approval {
            agent: "a1",
            request: "r1",
        },
        action: AutomaticAction::ReviewApproval,
    };
    assert_eq!(
        plan_automatic_upsert("owner", trigger, Some(action)),
        Some(AutomaticUpsert {
            key: AutomaticKey {
                kind: "agent_approval_needed",
                object: "a1",
                cause: CauseIdentity::Id("r1")
            },
            recipient: "owner",
            upsert: true,
            insert_only: "$setOnInsert",
        })
    );
    assert_eq!(plan_automatic_upsert("owner", trigger, None), None);
    assert_eq!(
        plan_automatic_upsert(
            "owner",
            AutomaticTrigger::AgentApproval {
                agent: "a1",
                request: ""
            },
            Some(AvailableAction {
                cause: AutomaticCause::Approval {
                    agent: "a1",
                    request: ""
                },
                ..action
            })
        ),
        None
    );
    for owner in ["first", "second"] {
        let credit = AutomaticTrigger::CreditUsedUp {
            issuer: "nyx",
            service: "cma",
            episode: "1",
        };
        let evidence = AvailableAction {
            subject: owner,
            cause: AutomaticCause::ExhaustedCredit {
                issuer: "nyx",
                service: "cma",
                episode: "1",
            },
            action: AutomaticAction::AddCredit,
        };
        assert_eq!(
            plan_automatic_upsert(owner, credit, Some(evidence))
                .unwrap()
                .key
                .cause,
            CauseIdentity::BillingEpisode {
                owner,
                service: "cma",
                id: "1"
            }
        );
    }
}

#[test]
fn automatic_copy_uses_current_policy_and_retained_runtime() {
    use cma_notifications::triggers::*;
    for (kind, policy, copy) in [
        (
            AutomaticKind::FirstReminder,
            DeletionPolicy::Off,
            Some(AutomaticCopy::FirstReminder),
        ),
        (
            AutomaticKind::SecondReminder,
            DeletionPolicy::Off,
            Some(AutomaticCopy::SecondReminder),
        ),
        (
            AutomaticKind::FirstReminder,
            DeletionPolicy::On { earliest_at: None },
            Some(AutomaticCopy::FirstReminderWithDeletion),
        ),
        (
            AutomaticKind::SecondReminder,
            DeletionPolicy::On { earliest_at: None },
            None,
        ),
        (
            AutomaticKind::SecondReminder,
            DeletionPolicy::On {
                earliest_at: Some(90),
            },
            Some(AutomaticCopy::SecondReminderWithDeletion { earliest_at: 90 }),
        ),
    ] {
        assert_eq!(
            plan_automatic_copy(kind, policy, RetainedRuntime::Unavailable),
            copy
        );
    }
    for (runtime, copy) in [
        (
            RetainedRuntime::Running { version: "3.1" },
            Some(AutomaticCopy::RuntimeUpdateFailedRunning { version: "3.1" }),
        ),
        (
            RetainedRuntime::Paused { version: "2.9" },
            Some(AutomaticCopy::RuntimeUpdateFailedPaused { version: "2.9" }),
        ),
        (RetainedRuntime::Paused { version: "" }, None),
        (RetainedRuntime::Unavailable, None),
    ] {
        assert_eq!(
            plan_automatic_copy(
                AutomaticKind::RuntimeUpdateFailed,
                DeletionPolicy::Off,
                runtime
            ),
            copy
        );
    }
}

#[test]
fn automatic_text_parts_use_name_date_and_retained_version() {
    use cma_notifications::triggers::{automatic_text_parts, AutomaticCopy, TextPart};

    assert_eq!(
        automatic_text_parts(AutomaticCopy::FirstReminder, "Studio"),
        [
            TextPart::Text("Studio"),
            TextPart::Text(" has been paused for 30 days. Resume it if you still need it."),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
        ]
    );
    assert_eq!(
        automatic_text_parts(
            AutomaticCopy::SecondReminderWithDeletion { earliest_at: 90 },
            "Studio"
        ),
        [
            TextPart::Text("Studio"),
            TextPart::Text(" is still paused and can be deleted from "),
            TextPart::DeletionDate(90),
            TextPart::Text(" on. Resume it to keep it."),
            TextPart::Text(""),
        ]
    );
    assert_eq!(
        automatic_text_parts(
            AutomaticCopy::RuntimeUpdateFailedPaused { version: "v1" },
            "Studio"
        ),
        [
            TextPart::Text("The runtime update for Sandbox "),
            TextPart::Text("Studio"),
            TextPart::Text(" failed. It is now on "),
            TextPart::Text("v1"),
            TextPart::Text(" and is paused."),
        ]
    );
}

#[test]
fn automatic_publication_uses_only_actionable_post_images() {
    use cma_notifications::triggers::*;

    let before = ResourceObservation {
        id: "s1",
        owner: "owner",
        status: "pausing",
    };
    let paused = ResourceObservation {
        status: "paused",
        ..before
    };
    for origin in [
        None,
        Some("manual"),
        Some("spend_stop"),
        Some("prepaid_funding"),
    ] {
        assert_eq!(
            plan_published_notice(
                before,
                paused,
                PublishedCause::SandboxPause {
                    operation: "op",
                    retained_origin: origin
                }
            ),
            None
        );
    }
    let pause = PublishedCause::SandboxPause {
        operation: "op",
        retained_origin: Some("inactivity"),
    };
    assert_eq!(
        plan_published_notice(before, paused, pause)
            .unwrap()
            .trigger,
        AutomaticTrigger::SandboxPaused {
            sandbox: "s1",
            operation: "op",
            origin: PauseOrigin::Inactivity
        }
    );
    assert_eq!(
        plan_published_notice(
            before,
            ResourceObservation {
                owner: "other",
                ..paused
            },
            pause
        ),
        None
    );
    assert_eq!(
        plan_published_notice(before, ResourceObservation { id: "s2", ..paused }, pause),
        None
    );

    let rotating = ResourceObservation {
        status: "rotating",
        ..before
    };
    let active = ResourceObservation {
        status: "active",
        ..paused
    };
    let success = PublishedCause::RuntimeUpdate {
        operation: "up",
        rollback: false,
    };
    let failure = PublishedCause::RuntimeUpdate {
        operation: "up",
        rollback: true,
    };
    assert_eq!(
        plan_published_notice(rotating, active, success)
            .unwrap()
            .trigger,
        AutomaticTrigger::RuntimeUpdateFinished {
            sandbox: "s1",
            operation: "up"
        }
    );
    assert_eq!(plan_published_notice(rotating, paused, success), None);
    for after in [paused, active] {
        assert_eq!(
            plan_published_notice(rotating, after, failure)
                .unwrap()
                .trigger,
            AutomaticTrigger::RuntimeUpdateFailed {
                sandbox: "s1",
                operation: "up"
            }
        );
    }

    let agent = ResourceObservation {
        id: "a1",
        owner: "owner",
        status: "working",
    };
    let waiting = ResourceObservation {
        status: "waiting_approval",
        ..agent
    };
    let request = PublishedCause::PendingApproval {
        agent: "a1",
        request: "r1",
    };
    assert_eq!(
        plan_published_notice(agent, waiting, request)
            .unwrap()
            .trigger,
        AutomaticTrigger::AgentApproval {
            agent: "a1",
            request: "r1"
        }
    );
    assert_eq!(plan_published_notice(agent, agent, request), None);
    assert_eq!(
        plan_published_notice(
            agent,
            waiting,
            PublishedCause::PendingApproval {
                agent: "a2",
                request: "r1"
            }
        ),
        None
    );
}

#[test]
fn notification_link_retains_wire_kind_and_identifier() {
    use cma_notifications::service::NotificationLink;
    use cma_types::{AgentId, SandboxId};
    use serde_json::{from_value, json, to_value};

    for (link, wire) in [
        (
            NotificationLink::Sandbox(SandboxId("sandbox:1".into())),
            json!({ "kind": "sandbox", "id": "sandbox:1" }),
        ),
        (
            NotificationLink::Agent(AgentId("agent:2".into())),
            json!({ "kind": "agent", "id": "agent:2" }),
        ),
        (
            NotificationLink::PlatformSettings,
            json!({ "kind": "platform_settings" }),
        ),
        (NotificationLink::Usage, json!({ "kind": "usage" })),
    ] {
        assert_eq!(to_value(&link).unwrap(), wire);
        assert_eq!(from_value::<NotificationLink>(wire).unwrap(), link);
    }
    assert!(from_value::<NotificationLink>(json!({ "kind": "sandbox" })).is_err());
    assert!(from_value::<NotificationLink>(json!({ "kind": "other", "id": "x" })).is_err());
}
