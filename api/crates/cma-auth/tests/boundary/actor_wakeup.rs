use cma_auth::{
    actor_rules::{ActorActivation, ActorAuthority, ActorGrantScope},
    actor_wakeup_rules::*,
};

fn item(state: ActorWakeupState) -> ActorWakeup {
    ActorWakeup {
        notification_id: "note".into(),
        state,
    }
}

fn actor(platform: &str) -> ActorIdentity<'_> {
    ActorIdentity {
        binding: "binding",
        channel: "channel",
        conversation: "conversation",
        actor: "actor",
        platform,
    }
}

fn custody(incarnation: &'static str, source_event: &'static str) -> WakeupCustody<'static> {
    WakeupCustody {
        actor: actor("platform"),
        subject: "subject",
        incarnation,
        origin: OriginIdentity {
            binding_generation: 7,
            provider_conversation: "provider-conversation",
            agent: "agent",
            worktree: "worktree",
            source_provider_conversation: Some("provider-conversation"),
            source: "source",
            source_conversation: "conversation",
            source_event,
            source_reference: "ref",
            reply_target: "reply",
            reply_expires_at: 110,
        },
    }
}

#[test]
fn continuation_uses_exact_reference_and_live_ordinary_grant() {
    let grant = "a".repeat(32);
    let notice = "b".repeat(64);
    let good = (
        Some("cma1"),
        Some("cont"),
        Some(grant.as_str()),
        Some(notice.as_str()),
    );
    assert_eq!(
        wakeup_reference(good.0, good.1, good.2, good.3, None),
        Some((grant.as_str(), notice.as_str()))
    );
    assert_eq!(
        wakeup_reference(good.0, good.1, good.2, good.3, Some("")),
        None
    );
    assert_eq!(
        wakeup_reference(Some("other"), good.1, good.2, good.3, None),
        None
    );
    assert_eq!(
        wakeup_reference(good.0, good.1, good.2, Some(&notice.to_uppercase()), None),
        None
    );
    assert!(wakeup_continuation_scope(ActorGrantScope::OrdinaryCma));
    assert!(!wakeup_continuation_scope(ActorGrantScope::BotManagement));
    let acknowledged = item(ActorWakeupState::Acknowledged {
        receipt: "receipt".into(),
    });
    assert!(wakeup_continuation_matches(&acknowledged, "note"));
    assert!(!wakeup_continuation_matches(&acknowledged, "other"));
    assert!(!wakeup_continuation_matches(
        &item(ActorWakeupState::Cancelled),
        "note"
    ));
    assert!(wakeup_reply_is_live(11, 10));
    assert!(!wakeup_reply_is_live(10, 10));
}

#[test]
fn wakeup_checks_retain_actor_and_origin_identity() {
    assert!(wakeup_actor_matches(&actor("platform"), &actor("platform")));
    assert!(!wakeup_actor_matches(&actor("platform"), &actor("other")));
    let owner = cma_types::SubjectId::new("owner");
    let live = ActorAuthority {
        active: true,
        revoked: false,
        link_id: "link",
        subject: Some(&owner),
        incarnation: Some("current"),
        activation: &ActorActivation::BrowserConsent,
    };
    assert!(wakeup_authority_matches(
        &live,
        &actor("platform"),
        &live,
        &actor("platform")
    ));
    let different_actor = ActorIdentity {
        actor: "other",
        ..actor("platform")
    };
    assert!(!wakeup_authority_matches(
        &live,
        &actor("platform"),
        &live,
        &different_actor
    ));
    let retained = custody("current", "event");
    assert!(wakeup_custody_matches(
        &retained,
        &custody("current", "event")
    ));
    assert!(!wakeup_custody_matches(&retained, &custody("old", "event")));
    assert!(!wakeup_custody_matches(
        &retained,
        &custody("current", "other")
    ));
}

#[test]
fn wakeup_claim_checks_exact_due_time_and_live_row() {
    let pending = item(ActorWakeupState::Pending { retry_at: 10 });
    assert_eq!(pending.due_at(), Some(10));
    assert_eq!(wakeup_claim_due_at(&pending, "note", true, false), Some(10));
    assert!(wakeup_is_due(10, 10));
    assert!(!wakeup_is_due(10, 9));
    assert_eq!(wakeup_claim_due_at(&pending, "other", true, false), None);
    assert_eq!(wakeup_claim_due_at(&pending, "note", false, false), None);
    assert_eq!(wakeup_claim_due_at(&pending, "note", true, true), None);
    let claimed = item(ActorWakeupState::Claimed {
        holder: "worker".into(),
        lease_until: 15,
    });
    assert_eq!(claimed.due_at(), Some(15));
    assert_eq!(wakeup_claim_due_at(&claimed, "note", true, false), Some(15));
    let cancelled = item(ActorWakeupState::Cancelled);
    assert_eq!(cancelled.due_at(), None);
    assert_eq!(wakeup_claim_due_at(&cancelled, "note", true, false), None);
}

#[test]
fn wakeup_worker_limits_and_text_boundaries_are_exact() {
    assert_eq!(wakeup_read_limit(0), None);
    assert_eq!(wakeup_read_limit(1), Some(1));
    assert_eq!(wakeup_read_limit(100), Some(100));
    assert_eq!(wakeup_read_limit(101), Some(100));
    for (request, lease_until) in [(9, 17), (11, 18), (301, 307)] {
        assert_eq!(
            wakeup_claimed("worker", 7, request),
            ActorWakeupState::Claimed {
                holder: "worker".into(),
                lease_until,
            }
        );
    }
    assert_eq!(
        wakeup_released(7, 0),
        ActorWakeupState::Pending { retry_at: 7 }
    );
    assert_eq!(
        wakeup_released(7, 301),
        ActorWakeupState::Pending { retry_at: 307 }
    );
    assert_eq!(wakeup_attempts(), 4);
    assert_eq!(advance_wakeup_revision(7), 8);
    assert_eq!(
        advance_wakeup_revision(i64::MAX as u64),
        i64::MAX as u64 + 1
    );
    assert!(valid_wakeup_text(WakeupText::Holder, &"é".repeat(64)));
    assert!(!valid_wakeup_text(WakeupText::Holder, &"é".repeat(65)));
    assert!(valid_wakeup_text(WakeupText::Receipt, &"a".repeat(512)));
    assert!(!valid_wakeup_text(WakeupText::Receipt, &"a".repeat(513)));
    assert!(!valid_wakeup_text(WakeupText::Holder, ""));
    assert!(!valid_wakeup_text(WakeupText::Receipt, "a\u{9f}"));
    assert!(valid_wakeup_text(WakeupText::Receipt, " "));
    assert!(wakeup_holder_allowed(&"é".repeat(64)));
    assert!(!wakeup_holder_allowed(&"é".repeat(65)));
    assert_eq!(
        wakeup_acknowledgment("receipt "),
        Some(ActorWakeupState::Acknowledged {
            receipt: "receipt ".into(),
        })
    );
    assert_eq!(wakeup_acknowledgment("a\u{9f}"), None);
}

#[test]
fn lease_changes_require_exact_notification_holder_and_expiry() {
    let claimed = item(ActorWakeupState::Claimed {
        holder: "worker".into(),
        lease_until: 15,
    });
    let ack = ActorWakeupState::Acknowledged {
        receipt: "receipt".into(),
    };
    assert_eq!(
        wakeup_change(&claimed, "note", "worker", &ack),
        WakeupChange::CheckLease { expires_at: 15 }
    );
    assert!(wakeup_reply_is_live(15, 14));
    assert!(!wakeup_reply_is_live(15, 15));
    assert_eq!(
        wakeup_change(&claimed, "note", "wrong", &ack),
        WakeupChange::Conflict
    );
    assert_eq!(
        wakeup_change(&claimed, "note", "wrong", &claimed.state),
        WakeupChange::AlreadyApplied
    );
    assert_eq!(
        wakeup_change(&claimed, "other", "worker", &claimed.state),
        WakeupChange::WrongNotification
    );
    let completed = item(ack.clone());
    assert!(wakeup_same_state(&completed.state, &ack));
    assert_eq!(
        wakeup_change(&completed, "note", "old", &ack),
        WakeupChange::AlreadyApplied
    );
    assert_eq!(
        wakeup_change(&completed, "note", "old", &ActorWakeupState::Cancelled),
        WakeupChange::Conflict
    );
}

#[test]
fn wakeup_serde_preserves_its_stored_shape() {
    let stored = r#"{"notification_id":"note","state":{"state":"claimed","holder":"worker","lease_until":15}}"#;
    let row: ActorWakeup = serde_json::from_str(stored).unwrap();
    assert_eq!(serde_json::to_string(&row).unwrap(), stored);
    let unknown = r#"{"state":"pending","retry_at":1,"extra":2}"#;
    assert!(serde_json::from_str::<ActorWakeupState>(unknown).is_err());
}

#[test]
fn wakeup_receipt_accepts_the_same_scalars_as_rusts_control_check() {
    let mut encoded = [0; 4];
    for value in 0..=char::MAX as u32 {
        if let Some(scalar) = char::from_u32(value) {
            assert_eq!(
                wakeup_acknowledgment(scalar.encode_utf8(&mut encoded)).is_some(),
                !scalar.is_control(),
                "scalar U+{value:04X}",
            );
        }
    }
}

#[test]
fn actor_confirmation_keeps_sender_subject_and_revision() {
    use cma_auth::actor_rules::{actor_confirmation_entry, ActorConfirmationEntry::*};
    use cma_types::SubjectId;

    let subject = SubjectId::new("owner");
    let other = SubjectId::new("other");
    let sender = actor("widget");
    let foreign = actor("elsewhere");
    let legacy = ActorAuthority {
        active: true,
        revoked: false,
        link_id: "link",
        subject: Some(&subject),
        incarnation: Some("incarnation"),
        activation: &ActorActivation::LegacyChatProof,
    };
    assert_eq!(actor_confirmation_entry(&legacy, &sender, &sender, 9, 3, &subject), CheckActiveCode);
    assert_eq!(actor_confirmation_entry(&legacy, &sender, &sender, 9, 0, &subject), Refuse);
    assert_eq!(actor_confirmation_entry(&legacy, &sender, &sender, 9, 10, &subject), Refuse);
    assert_eq!(actor_confirmation_entry(&legacy, &sender, &foreign, 9, 3, &subject), Refuse);
    assert_eq!(actor_confirmation_entry(&legacy, &sender, &sender, 9, 3, &other), Refuse);
    let pending = ActorAuthority { active: false, ..legacy };
    assert_eq!(actor_confirmation_entry(&pending, &sender, &sender, 9, 9, &subject), CheckPendingExpiry);
    assert_eq!(actor_confirmation_entry(&pending, &sender, &sender, 9, 8, &subject), Refuse);
    let revoked = ActorAuthority { revoked: true, ..pending };
    assert_eq!(actor_confirmation_entry(&revoked, &sender, &sender, 9, 9, &subject), Refuse);
    let browser = ActorAuthority { activation: &ActorActivation::BrowserConsent, ..pending };
    assert_eq!(actor_confirmation_entry(&browser, &sender, &sender, 9, 9, &subject), Refuse);
}

#[test]
fn actor_confirmation_requires_strict_expiry_and_attempt_room() {
    use cma_auth::actor_rules::actor_confirmation_window;

    assert!(actor_confirmation_window(21, 20, 4));
    assert!(!actor_confirmation_window(21, 21, 4));
    assert!(!actor_confirmation_window(21, 22, 4));
    assert!(!actor_confirmation_window(21, 20, 5));
}

#[test]
fn actor_confirmation_preserves_custody_and_writes_once() {
    use cma_auth::actor_rules::{
        actor_confirmation_action, ActorConfirmationAction::*,
        ActorConfirmationEntry::{CheckActiveCode, CheckPendingExpiry},
    };

    assert_eq!(
        actor_confirmation_action(CheckActiveCode, Some("one"), Some("one"), 9, 4),
        ReuseAfterCustody
    );
    assert_eq!(
        actor_confirmation_action(CheckActiveCode, Some("one"), Some("other"), 9, 4),
        Refuse
    );
    assert_eq!(
        actor_confirmation_action(CheckPendingExpiry, Some("one"), Some("one"), 9, 4),
        ActivateAfterCustody { revision: 10 }
    );
    assert_eq!(
        actor_confirmation_action(CheckPendingExpiry, None, None, 9, 4),
        RecordFailure { revision: 10, failures: 5 }
    );
    assert_eq!(
        actor_confirmation_action(CheckPendingExpiry, Some("one"), Some("other"), i64::MAX as u64, 0),
        RecordFailure { revision: (i64::MAX as u64) + 1, failures: 1 }
    );
}

#[test]
fn actor_sender_limits_are_utf8_bytes_and_refuse_controls() {
    use cma_auth::actor_rules::actor_sender_field_allowed;

    assert!(actor_sender_field_allowed("é", 2));
    assert!(!actor_sender_field_allowed("é", 1));
    assert!(!actor_sender_field_allowed("", 2));
    assert!(actor_sender_field_allowed(" ", 1));
    assert!(!actor_sender_field_allowed("\u{85}", 2));
}

#[test]
fn actor_sender_uses_all_fields_and_the_platform_limit() {
    use cma_auth::actor_rules::actor_sender_identity_allowed;

    let valid = actor("widget");
    assert!(actor_sender_identity_allowed(&valid));
    let platform = "é".repeat(16);
    let longer_platform = "é".repeat(17);
    assert!(actor_sender_identity_allowed(&actor(&platform)));
    assert!(!actor_sender_identity_allowed(&actor(&longer_platform)));
    assert!(!actor_sender_identity_allowed(&ActorIdentity { conversation: "", ..valid }));
    let binding = "é".repeat(256);
    let too_long = "é".repeat(257);
    assert!(actor_sender_identity_allowed(&ActorIdentity { binding: &binding, ..valid }));
    assert!(!actor_sender_identity_allowed(&ActorIdentity { binding: &too_long, ..valid }));
}

#[test]
fn actor_origin_preserves_source_refusal_priority() {
    use cma_auth::actor_rules::ActorOriginFacts;
    use cma_types::StoreError;

    let mut facts = ActorOriginFacts {
        binding_generation: 0, provider_conversation: "provider", sandbox_agent: "agent",
        worktree: "worktree", event_channel: "channel", actor_channel: "channel",
        event_conversation: "conversation", actor_conversation: "conversation",
        event_provider_conversation: Some("provider"), reply_ref: "ref", reply_expires_at: 9,
    };
    assert!(matches!(facts.validate_after_source(Err(7)), Err(StoreError::Unavailable(detail))
        if detail == "actor link store is unavailable"));
    assert!(matches!(facts.validate_after_source(Ok::<(), u64>(())), Err(StoreError::Malformed(detail))
        if detail == "actor link origin is invalid"));
    facts.binding_generation = 1;
    assert!(facts.validate_after_source(Ok::<(), u64>(())).is_ok());
}

#[test]
fn actor_record_key_matches_the_original_derived_key() {
    use cma_auth::actor_rules::actor_record_key_matches;

    assert!(actor_record_key_matches("digest", "digest"));
    assert!(!actor_record_key_matches("digest", "Digest"));
    assert!(!actor_record_key_matches("digest", "digest-prefix"));
}

#[test]
fn actor_record_orders_the_original_optional_evidence() {
    use cma_auth::actor_rules::{actor_record_checks, ActorRecordCheck::*};

    assert_eq!(
        actor_record_checks(Some(3), Some("consent"), Some(true)),
        [Some(Origin(3)), Some(Consent("consent")), Some(Wakeup(true))]
    );
    assert_eq!(
        actor_record_checks(None::<u64>, Some("same"), None::<bool>),
        [None, Some(Consent("same")), None]
    );
}
