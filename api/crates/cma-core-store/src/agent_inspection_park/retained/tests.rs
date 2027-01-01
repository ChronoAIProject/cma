use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer3_adapter::owner_protocol::{OwnershipFailureReason, OwnershipPhase};

const AGENT: &str = "agt_fixture";

fn fixture_binding() -> Document {
    doc! {"runtime_id": "runtime", "runtime_version": "fixture", "bound_at": "fixture", "boot_id": "a"}
}

fn numbered_marker(binding: &Document) -> Document {
    let lease = ActiveOpLease::successor(
        None,
        "fixture-open".into(),
        MajorOpKind::StartAgent,
        "first".into(),
        1,
    )
    .unwrap()
    .take_over("replacement".into(), 6_001)
    .unwrap();
    let generation = 1_i64;
    let id = observation_id(&AgentId(AGENT.into()), &lease, generation).unwrap();
    doc! {
        "version": 1_i64, "revision": 4_i64, "operation": &lease.op_id,
        "fence": i64::try_from(lease.op_fence).unwrap(), "epoch": 7_i64,
        "originating_fence": i64::try_from(lease.originating_fence()).unwrap(),
        "phase": "challenge", "reason": "http_auth_refused", "http_status": Bson::Null,
        "binding": binding, "generation": generation, "id": id,
    }
}

#[test]
fn mixed_or_incomplete_numbered_marker_does_not_permit_recovery() {
    let connection = doc! {"conversation_id": "conversation", "runtime_generation": 1_i64,
    "settled_fence": 3_i64};
    let binding = fixture_binding();
    let numbered = numbered_marker(&binding);
    let mut mixed = numbered.clone();
    mixed.insert("connection", &connection);
    let mut incomplete = numbered.clone();
    incomplete.remove("originating_fence");
    let mut invalid_origin = numbered.clone();
    invalid_origin.insert("originating_fence", 5_i64);
    let mut invalid_identity = numbered.clone();
    invalid_identity.insert("id", uuid::Uuid::new_v4().to_string());
    let mut invalid_generation = numbered.clone();
    invalid_generation.insert("generation", "1");
    let mut wrong_generation = numbered;
    wrong_generation.insert("generation", 2_i64);
    for invalid in [
        mixed,
        incomplete,
        invalid_origin,
        invalid_identity,
        invalid_generation,
        wrong_generation,
    ] {
        assert!(matches!(
            for_recovery(
                AGENT,
                Some(&Bson::Document(invalid)),
                &connection,
                &binding,
                8
            ),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}

fn refusal<'a>(connection: &'a Document, binding: &'a Document, epoch: i64) -> RetainedRefusal<'a> {
    RetainedRefusal {
        agent: AGENT,
        revision: 4,
        epoch,
        connection,
        binding,
        failure: OwnershipFailure::new(
            OwnershipPhase::Challenge,
            OwnershipFailureReason::HttpAuthRefused,
        ),
    }
}

#[test]
fn corrupt_custody_does_not_permit_recovery() {
    let connection = doc! {"conversation_id": "conversation", "runtime_generation": 1_i64,
    "settled_fence": 3_i64};
    let binding = fixture_binding();
    for (field, value) in [
        ("version", Bson::String("1".into())),
        ("connection", Bson::Null),
        ("binding", Bson::Document(doc! {})),
        (
            "binding",
            Bson::Document(
                doc! {"runtime_id": "runtime", "runtime_version": false, "bound_at": "fixture"},
            ),
        ),
        ("operation", Bson::String("op".into())),
    ] {
        let mut marker = doc! {
            "version": 1_i64, "generation": 1_i64, "revision": 4_i64, "epoch": 7_i64,
            "connection": &connection, "binding": &binding,
            "id": uuid::Uuid::new_v4().to_string(),
        };
        marker.insert(field, value);
        assert!(matches!(
            for_recovery(
                AGENT,
                Some(&Bson::Document(marker)),
                &connection,
                &binding,
                7
            ),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}

#[test]
fn malformed_spent_probe_flag_does_not_allow_another_probe() {
    let connection = doc! {"conversation_id": "conversation", "runtime_generation": 1_i64,
    "settled_fence": 3_i64};
    let binding = fixture_binding();
    let mut refusal = refusal(&connection, &binding, 7);
    let (_, mut marker, _) = refusal.marker(None).unwrap();
    marker.insert("probe_spent", "true");
    refusal.failure =
        OwnershipFailure::new(OwnershipPhase::Challenge, OwnershipFailureReason::Deadline);
    assert!(matches!(
        refusal.marker(Some(&Bson::Document(marker))),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn retained_park_replays_and_an_operator_retry_is_consumed_once() {
    let connection = doc! {
        "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 3_i64,
    };
    let binding = fixture_binding();
    let (id, first, probe) = refusal(&connection, &binding, 7).marker(None).unwrap();
    assert!(!probe && uuid::Uuid::parse_str(&id).is_ok());
    let parked = Bson::Document(first.clone());
    // A fresh park from the same inputs never reuses an earlier review identity.
    let (fresh, _, _) = refusal(&connection, &binding, 7).marker(None).unwrap();
    assert_ne!(fresh, id);
    // Custody compares the fence by value after its type check, never by conversion.
    assert!(!format!("{:?}", custody("$park")).contains("$toLong"));
    let (replayed, _, _) = refusal(&connection, &binding, 7)
        .marker(Some(&parked))
        .unwrap();
    assert_eq!(replayed, id);
    assert!(matches!(
        for_recovery(AGENT, Some(&parked), &connection, &binding, 8).unwrap(),
        RetainedClaim::Hold
    ));
    let mut retry = first.clone();
    retry.insert("retry", true);
    let RetainedClaim::Consume { marker, .. } = for_recovery(
        AGENT,
        Some(&Bson::Document(retry)),
        &connection,
        &binding,
        8,
    )
    .unwrap() else {
        panic!("an operator retry must be consumed");
    };
    assert_ne!(marker.get_str("id").unwrap(), id);
    assert_eq!(marker.get_i64("epoch").unwrap(), 8);
    assert!(marker.get_bool("retry_claimed").unwrap() && !marker.contains_key("retry"));
    let claimed = Bson::Document(marker.clone());
    let (next, again, _) = refusal(&connection, &binding, 8)
        .marker(Some(&claimed))
        .unwrap();
    assert_ne!(next, marker.get_str("id").unwrap());
    assert!(again.get_bool("probe_spent").unwrap());
    // A new operation advances the fence: the old park no longer holds the conversation.
    let other = doc! {
        "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 4_i64,
    };
    assert!(matches!(
        for_recovery(AGENT, Some(&claimed), &other, &binding, 8).unwrap(),
        RetainedClaim::Proceed
    ));
    let numbered = numbered_marker(&binding);
    assert!(matches!(
        for_recovery(
            AGENT,
            Some(&Bson::Document(numbered)),
            &connection,
            &binding,
            8
        )
        .unwrap(),
        RetainedClaim::Proceed
    ));
}

#[test]
fn malformed_retained_identity_flags_and_probe_date_refuse_recovery_and_refusal() {
    let connection = doc! {
        "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 3_i64,
    };
    let binding = fixture_binding();
    let refusal = refusal(&connection, &binding, 7);
    let (_, original, _) = refusal.marker(None).unwrap();
    let mut unrelated = original.clone();
    unrelated
        .get_document_mut("connection")
        .unwrap()
        .insert("conversation_id", "different");
    assert!(matches!(
        for_recovery(
            AGENT,
            Some(&Bson::Document(unrelated.clone())),
            &connection,
            &binding,
            8
        )
        .unwrap(),
        RetainedClaim::Proceed
    ));
    unrelated.insert("probe_spent", "true");
    let mut missing_id = original.clone();
    missing_id.insert("retry", true);
    missing_id.remove("id");
    let mut malformed_id = missing_id.clone();
    malformed_id.insert("id", "invalid-uuid");
    let mut malformed_date = original.clone();
    malformed_date.insert("probe_at", "invalid-date");
    let mut malformed_date_with_retry = malformed_date.clone();
    malformed_date_with_retry.insert("retry", true);
    for (name, malformed) in [
        ("unrelated flag", unrelated),
        ("missing id", missing_id),
        ("malformed id", malformed_id),
        ("malformed probe date", malformed_date),
        ("malformed probe date with retry", malformed_date_with_retry),
    ] {
        let prior = Bson::Document(malformed);
        assert!(
            matches!(
                for_recovery(AGENT, Some(&prior), &connection, &binding, 8),
                Err(SandboxStoreError::Corrupt(_))
            ),
            "{name}: recovery must refuse corrupt custody"
        );
        assert!(
            matches!(
                refusal.marker(Some(&prior)),
                Err(SandboxStoreError::Corrupt(_))
            ),
            "{name}: refusal must preserve corrupt custody"
        );
    }

    let mut due = original;
    due.insert("probe_at", mongodb::bson::DateTime::from_millis(0));
    assert!(matches!(
        for_recovery(AGENT, Some(&Bson::Document(due)), &connection, &binding, 8).unwrap(),
        RetainedClaim::Consume { .. }
    ));
}

#[test]
fn confirmed_retained_park_requires_the_consumed_retry_flags() {
    let connection = doc! {
        "conversation_id": "conversation", "runtime_generation": 1_i64, "settled_fence": 3_i64,
    };
    let binding = fixture_binding();
    let (_, mut queued, _) = refusal(&connection, &binding, 7).marker(None).unwrap();
    queued.insert("retry", true);
    let RetainedClaim::Consume { mut marker, .. } = for_recovery(
        AGENT,
        Some(&Bson::Document(queued)),
        &connection,
        &binding,
        8,
    )
    .unwrap() else {
        panic!("operator retry must be consumed");
    };
    marker.insert("inspection_confirmed", true);
    assert!(matches!(
        for_recovery(
            AGENT,
            Some(&Bson::Document(marker.clone())),
            &connection,
            &binding,
            8
        ),
        Ok(RetainedClaim::Retire(stored)) if stored == marker
    ));
    for flag in ["retry_claimed", "probe_spent"] {
        let mut incomplete = marker.clone();
        incomplete.remove(flag);
        assert!(matches!(
            for_recovery(
                AGENT,
                Some(&Bson::Document(incomplete)),
                &connection,
                &binding,
                8
            ),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}
