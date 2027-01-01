use super::operation_phase::Unanswered;
use super::retained_decisions::sandbox;
use super::retained_revive_readback::{revive, unreachable_session, unreachable_store};
use cma_core_store::sandbox_transactions::operation_claims::LostIssuance;
use cma_core_store::sandbox_transactions::operator_retirement::credential_owner;
use cma_core_store::sandbox_transactions::operator_retirement_rules::CredentialOwner;
use cma_core_store::sandbox_transactions::phase_write_rules::MeasuredOutcome;
use cma_core_store::sandbox_transactions::takeover_guards::rules::{
    debt_settles_mint, first_credential_is_open, guard_waits_for_mint, issuer_held_the_operation,
    mint_records_agree, no_credential_was_stored, sandbox_names_guard, settlement_is_complete,
    unanswered_mint, DebtIdentity, FirstCredential, LostMint, MintDebt, MintGuard, MintIssuer,
    SettledWork,
};
use cma_core_store::sandbox_transactions::takeover_guards::{
    create_guard, debt_answers, expected_debt, first_key_is_open, guard_keeps_request,
    holder_reserved, lost_request, settled_revive_mint, work_is_settled, MintIntent, MintState,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::outbox_debt::PreparedMintIdentity;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, Sandbox, SandboxCredentialAuthority,
    SandboxCredentialSource, ServiceConnectionSelection,
};
use layer2_core::{
    sandbox_shard_id, CompensationDebtKind, OutboxStatus, SandboxId, ServiceId, SubjectId,
};
use mongodb::bson::{deserialize_from_document, doc, Bson, Document};
use LostIssuance::{Predecessor, Settled};

/// A Create that was admitted under fence 3.
fn claimed(member: &str, fence: i64) -> OperationContext {
    let mut ctx = revive();
    ctx.lease = deserialize_from_document(doc! {
        "op_id": "create-a", "op_kind": "provision_sandbox", "op_fence": fence,
        "admitted_fence": 3_i64, "owner_member": member,
        "lease_until_ms": 100_i64, "deadline_at_ms": 200_i64, "phase": "executing",
    })
    .unwrap();
    ctx
}

/// The Create of member-a, still its own.
fn create() -> OperationContext {
    claimed("member-a", 3)
}

/// The same Create after another member has claimed it.
fn taken() -> OperationContext {
    claimed("member-b", 5)
}

/// A Sandbox that has never had a key.
fn unkeyed() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.credential.source = SandboxCredentialSource::Managed;
    sandbox.credential.key_generation = 0;
    sandbox.credential.current = None;
    sandbox.credential.pending = None;
    sandbox
}

/// The issuance that the Create recorded before it asked the provider.
fn issued() -> MintIntent {
    let ctx = create();
    MintIntent {
        sandbox_id: ctx.sandbox_id.clone(),
        owner: sandbox().owner,
        operation_id: ctx.keys().credential_issuance_key().to_string(),
        generation: 1,
        prepared: Some(PreparedMintIdentity {
            provider_identity: "provider".into(),
            request_digest: "digest".into(),
        }),
        holder: "member-a".into(),
        fence: 3,
        state: MintState::Unknown,
    }
}

const REQUEST: (&str, &str) = ("provider", "digest");

/// The guard as it was stored before the request.
fn guard() -> Document {
    doc! {
        "status": OutboxStatus::GuardPending.as_str(),
        "prepared": { "provider_identity": REQUEST.0, "request_digest": REQUEST.1 },
        "mint_issuing_member": "member-a",
        "mint_issuing_fence": 3_i64,
    }
}

/// The settled debt of the same issuance.
fn settled() -> Document {
    let intent = issued();
    let debt = expected_debt(&intent, intent.prepared.as_ref().unwrap()).unwrap();
    doc! {
        "_id": &debt.key,
        "debt_key": &debt.key,
        "kind": CompensationDebtKind::CredentialRevoke.as_str(),
        "sandbox_id": intent.sandbox_id.as_str(),
        "resource_kind": "sandbox",
        "resource_id": intent.sandbox_id.as_str(),
        "owner_id": intent.owner.as_str(),
        "op_id": "create-a",
        "op_fence": 3_i64,
        "shard_id": i32::from(sandbox_shard_id(intent.sandbox_id.as_str())),
        "status": OutboxStatus::Settled.as_str(),
        "source_guard": Bson::Null,
        "payload": { "targets": [{
            "kind": "mint",
            "mint_op_id": &intent.operation_id,
            "provider_identity": REQUEST.0,
            "request_digest": REQUEST.1,
        }] },
        "attempts": 1_i32,
        "created_at_ms": 10_i64,
        "next_attempt_at_ms": 20_i64,
        "settlement": { "at_ms": 30_i64, "evidence_id": "revoked" },
    }
}

/// The row with one field replaced, or removed.
fn with(mut row: Document, field: &str, value: Option<Bson>) -> Document {
    match value {
        Some(value) => row.insert(field, value),
        None => row.remove(field),
    };
    row
}

#[test]
fn every_credential_source_has_its_owner() {
    let connected = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new("github"),
                connection_id: "connection".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/repository".into(),
        },
    };
    let provided = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    let bound = SandboxCredentialSource::Binding {
        binding_id: "binding".into(),
        tool_endpoint: None,
    };
    for (source, owner, may_be_lost) in [
        (
            SandboxCredentialSource::Managed,
            CredentialOwner::Managed,
            true,
        ),
        (connected, CredentialOwner::ManagedConnection, true),
        (provided, CredentialOwner::Provided, false),
        (bound, CredentialOwner::Binding, false),
    ] {
        assert_eq!(credential_owner(&source), owner);
        assert_eq!(source.is_managed(), may_be_lost);
        let mut sandbox = unkeyed();
        sandbox.credential.source = source;
        assert_eq!(
            first_key_is_open(&create(), &sandbox),
            may_be_lost,
            "{owner:?}"
        );
    }
}

#[test]
fn only_a_first_managed_key_can_be_lost() {
    let ctx = create();
    assert!(first_key_is_open(&ctx, &unkeyed()));
    let authority = SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: "2026-12-31T00:00:00Z".into(),
        expires_at: "2027-01-31T00:00:00Z".into(),
        grant_fingerprint: "grant".into(),
    };
    let changes: [fn(&mut Sandbox, SandboxCredentialAuthority); 4] = [
        |sandbox, _| sandbox.id = SandboxId("sbx_other".into()),
        |sandbox, _| sandbox.credential.key_generation = 1,
        |sandbox, authority| sandbox.credential.current = Some(authority),
        |sandbox, authority| sandbox.credential.pending = Some(authority),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut sandbox = unkeyed();
        change(&mut sandbox, authority.clone());
        assert!(!first_key_is_open(&ctx, &sandbox), "change {index}");
    }
    assert!(first_credential_is_open(&FirstCredential::<(), ()> {
        sandbox: "own",
        claimed_sandbox: "own",
        owner: CredentialOwner::Managed,
        generation: 0,
        current: None,
        pending: None,
    }));
}

#[test]
fn only_the_unanswered_issuance_of_this_operation_is_lost() {
    let (ctx, taken, sandbox) = (create(), taken(), unkeyed());
    assert_eq!(
        lost_request(&ctx, &sandbox, &issued(), Settled),
        Some(REQUEST)
    );
    assert_eq!(
        lost_request(&taken, &sandbox, &issued(), Predecessor),
        Some(REQUEST)
    );
    // The holder itself has no predecessor, and neither has the same member.
    assert_eq!(lost_request(&ctx, &sandbox, &issued(), Predecessor), None);
    let own = claimed("member-a", 5);
    assert_eq!(lost_request(&own, &sandbox, &issued(), Predecessor), None);

    let changes: [fn(&mut MintIntent); 8] = [
        |intent| intent.sandbox_id = SandboxId("sbx_other".into()),
        |intent| intent.owner = SubjectId("other".into()),
        |intent| intent.operation_id.push('0'),
        |intent| intent.generation = 2,
        |intent| intent.fence = 2,
        |intent| intent.holder.clear(),
        |intent| intent.state = MintState::Accepted,
        |intent| intent.prepared = None,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut intent = issued();
        change(&mut intent);
        for (ctx, lost) in [(&ctx, Settled), (&taken, Predecessor)] {
            assert_eq!(
                lost_request(ctx, &sandbox, &intent, lost),
                None,
                "change {index}"
            );
        }
    }
    let unanswered = LostMint {
        sandbox: "own",
        issued_sandbox: "own",
        owner: "owner",
        issued_owner: "owner",
        operation: "mint",
        issued_operation: "mint",
        generation: 1,
        state: MintState::Unknown,
        prepared: Some(REQUEST),
        holder: "member-a",
        issued_fence: 3,
        admitted_fence: 3,
        claimed_fence: 3,
        member: "member-a",
        lost: Settled,
    };
    assert_eq!(unanswered_mint(&unanswered), Some(REQUEST));
}

#[test]
fn the_sandbox_names_its_guard() {
    let (ctx, sandbox) = (create(), unkeyed());
    let guard = create_guard(&ctx.lease, &sandbox);
    let row = doc! { "mint_dispatch_guard_key": &guard.debt_key };
    let stored = |row: &Document| {
        sandbox_names_guard(row.get_str("mint_dispatch_guard_key").ok(), &guard.debt_key)
    };
    assert!(stored(&row));
    for other in [doc! {}, doc! { "mint_dispatch_guard_key": Bson::Null }] {
        assert!(!stored(&other));
    }
    assert!(!stored(&doc! { "mint_dispatch_guard_key": "other" }));

    // A later claim keeps the key of the admitted operation and its own fence.
    let later = create_guard(&taken().lease, &sandbox);
    assert_eq!(later.debt_key, guard.debt_key);
    assert_eq!(later.mint_key, guard.mint_key);
    assert_eq!((later.origin.op_fence, later.origin.write_fence), (3, 5));
    assert_eq!((guard.origin.op_fence, guard.origin.write_fence), (3, 3));
}

#[test]
fn only_a_waiting_guard_of_the_same_request_counts() {
    assert!(guard_keeps_request(&guard(), REQUEST));
    let prepared = |provider: &str, digest: &str| {
        Some(Bson::from(
            doc! { "provider_identity": provider, "request_digest": digest },
        ))
    };
    for (field, value) in [
        ("status", None),
        ("status", Some(OutboxStatus::Pending.as_str().into())),
        ("status", Some(OutboxStatus::Settled.as_str().into())),
        ("guard_resolution", Some(Bson::Null)),
        ("prepared", None),
        ("prepared", Some("digest".into())),
        (
            "prepared",
            Some(doc! { "provider_identity": "provider" }.into()),
        ),
        ("prepared", prepared("other", "digest")),
        ("prepared", prepared("provider", "other")),
    ] {
        let changed = with(guard(), field, value);
        assert!(!guard_keeps_request(&changed, REQUEST), "{changed}");
    }
    assert!(guard_waits_for_mint(&MintGuard {
        status: Some("guard_pending"),
        resolved: false,
        prepared: Some(REQUEST),
        requested: REQUEST,
    }));
}

#[test]
fn the_guard_was_reserved_within_the_operation() {
    let (ctx, taken, intent) = (create(), taken(), issued());
    assert!(holder_reserved(&ctx, &guard(), &intent, Settled));
    assert!(holder_reserved(&taken, &guard(), &intent, Predecessor));
    for (field, value) in [
        ("mint_issuing_member", None),
        ("mint_issuing_member", Some("".into())),
        ("mint_issuing_member", Some("member-c".into())),
        ("mint_issuing_fence", None),
        // Only the stored integer width of the writer is a fence.
        ("mint_issuing_fence", Some(Bson::Int32(3))),
        ("mint_issuing_fence", Some(Bson::Int64(-1))),
        ("mint_issuing_fence", Some(Bson::Int64(2))),
        ("mint_issuing_fence", Some(Bson::Int64(6))),
    ] {
        let changed = with(guard(), field, value);
        assert!(!holder_reserved(&ctx, &changed, &intent, Settled));
        assert!(!holder_reserved(&taken, &changed, &intent, Predecessor));
    }
    // The claiming member reserved nothing before its own claim.
    let current = with(guard(), "mint_issuing_fence", Some(Bson::Int64(5)));
    assert!(holder_reserved(&taken, &current, &intent, Settled));
    assert!(!holder_reserved(&taken, &current, &intent, Predecessor));
    let own = claimed("member-a", 5);
    assert!(!holder_reserved(&own, &guard(), &intent, Predecessor));
    assert!(issuer_held_the_operation(&MintIssuer {
        issuer: Some("member-a"),
        fence: Some(3),
        holder: "member-a",
        admitted_fence: 3,
        claimed_fence: 3,
        member: "member-a",
        lost: Settled,
    }));
}

#[test]
fn a_stored_credential_was_not_lost() {
    assert!(no_credential_was_stored::<Document>(None));
    assert!(!no_credential_was_stored(Some(&doc! { "_id": "key" })));
}

#[test]
fn only_the_exact_settled_debt_answers() {
    let intent = issued();
    let debt = expected_debt(&intent, intent.prepared.as_ref().unwrap()).unwrap();
    assert!(debt_answers(&settled(), &intent, &debt));
    // Both stored integer widths carry the same number.
    let narrow = with(settled(), "op_fence", Some(Bson::Int32(3)));
    assert!(debt_answers(&narrow, &intent, &debt));

    for field in [
        "_id",
        "debt_key",
        "kind",
        "sandbox_id",
        "resource_kind",
        "resource_id",
        "owner_id",
        "status",
    ] {
        for value in [None, Some("other".into())] {
            let changed = with(settled(), field, value);
            assert!(!debt_answers(&changed, &intent, &debt), "{field}");
        }
    }
    for field in ["op_fence", "shard_id"] {
        for value in [None, Some(Bson::Int64(-1)), Some(Bson::Double(3.0))] {
            let changed = with(settled(), field, value);
            assert!(!debt_answers(&changed, &intent, &debt), "{field}");
        }
    }
    for value in [None, Some(doc! { "targets": [] }.into())] {
        assert!(!debt_answers(
            &with(settled(), "payload", value),
            &intent,
            &debt
        ));
    }
    // A guard of another debt must be recorded as absent, not left out.
    for value in [
        None,
        Some("guard".into()),
        Some(doc! {}.into()),
        Some(Bson::Array(vec![Bson::Null])),
        Some(Bson::Undefined),
        Some(Bson::Boolean(false)),
    ] {
        assert!(!debt_answers(
            &with(settled(), "source_guard", value),
            &intent,
            &debt
        ));
    }
    for field in [
        "guard_resolution",
        "prepared",
        "retirement_successor",
        "claim",
    ] {
        let changed = with(settled(), field, Some(Bson::Null));
        assert!(!debt_answers(&changed, &intent, &debt), "{field}");
    }
    let row = DebtIdentity {
        id: Some("debt"),
        debt_key: Some("debt"),
        kind: Some("credential_revoke"),
        sandbox: Some("own"),
        resource_kind: Some("sandbox"),
        resource: Some("own"),
        owner: Some("owner"),
        status: Some("settled"),
        fence: Some(3),
        shard: Some(9),
        payload: Some(&7),
        source_guard: Some(&Bson::Null),
        has_resolution: false,
        has_prepared: false,
        has_successor: false,
        has_claim: false,
    };
    let own = MintDebt {
        key: "debt",
        sandbox: "own",
        owner: "owner",
        fence: 3,
        shard: 9,
        payload: &7,
        source_guard: &Bson::Null,
    };
    let answers = |row: &DebtIdentity<'_, i32, Bson>| {
        debt_settles_mint(
            row,
            &own,
            |left, right| left == right,
            |left, right| left == right,
        )
    };
    assert!(answers(&row));
    // Only an explicit null says that no other debt guards the row.
    for source_guard in [None, Some(&Bson::Undefined), Some(&Bson::Boolean(false))] {
        assert!(!answers(&DebtIdentity {
            source_guard,
            ..row
        }));
    }
}

#[test]
fn a_settlement_needs_its_evidence() {
    let intent = issued();
    assert!(work_is_settled(&settled(), &intent));
    let settlement =
        |at: Bson, evidence: &str| Some(Bson::from(doc! { "at_ms": at, "evidence_id": evidence }));
    let longest = settlement(Bson::Int64(1), &"e".repeat(256));
    assert!(work_is_settled(
        &with(settled(), "settlement", longest),
        &intent
    ));
    let mut wider = doc! { "at_ms": 1_i64, "evidence_id": "revoked" };
    wider.insert("note", "more");
    for value in [
        None,
        Some(Bson::Null),
        Some(wider.into()),
        settlement(Bson::Int32(1), "revoked"),
        settlement(Bson::Int64(0), "revoked"),
        settlement(Bson::Int64(1), "  "),
        settlement(Bson::Int64(1), &"e".repeat(257)),
        // The whole stored text counts, also its outer space.
        settlement(Bson::Int64(1), &format!("{} ", "e".repeat(256))),
    ] {
        let changed = with(settled(), "settlement", value);
        assert!(!work_is_settled(&changed, &intent), "{changed}");
    }
    for field in ["attempts", "created_at_ms", "next_attempt_at_ms"] {
        for value in [None, Some(Bson::Int64(0)), Some(Bson::Double(1.0))] {
            let changed = with(settled(), field, value);
            assert!(!work_is_settled(&changed, &intent), "{field}");
        }
    }
    for value in [None, Some("".into()), Some("create-b".into())] {
        assert!(!work_is_settled(&with(settled(), "op_id", value), &intent));
    }
    assert!(!settlement_is_complete(&SettledWork {
        operation: Some("create"),
        derived: "mint",
        issued: "mint",
        attempts: Some(1),
        created_at_ms: Some(1),
        next_attempt_at_ms: Some(1),
        settlement: None,
    }));
}

#[tokio::test]
async fn an_unanswered_member_read_ends_the_lookup() {
    let store = unreachable_store().await;
    let scope = |buckets| WorkScope {
        member_instance_id: "member-a",
        protocol: 1,
        buckets,
        placement_revision: 3,
    };
    // Without a shard there is nobody to look up.
    assert_eq!(
        store
            .terminated_candidate_owners("members", &scope(&[]), 7)
            .await,
        Ok(Vec::new())
    );
    assert!(matches!(
        store
            .terminated_candidate_owners("members", &scope(&[4]), 7)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[tokio::test]
async fn an_unanswered_debt_read_settles_nothing() {
    let (database, _, mut session) = unreachable_session().await;
    let mut intent = issued();
    assert!(matches!(
        settled_revive_mint(&database, &mut session, &intent).await,
        Err(ApplyError::Driver(_))
    ));
    intent.fence = u64::MAX;
    assert!(matches!(
        settled_revive_mint(&database, &mut session, &intent).await,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    // An unrecorded request owes no debt that could be read.
    intent.prepared = None;
    assert!(matches!(
        settled_revive_mint(&database, &mut session, &intent).await,
        Ok(false)
    ));
}

#[tokio::test]
async fn an_unanswered_fence_writes_no_marker() {
    let mut store = Unanswered::new(None).await;
    store.kind = layer2_core::sandbox::lifecycle::MajorOpKind::ProvisionSandbox;
    assert!(matches!(
        store
            .phases()
            .mark_lost_create_issuance_rollback(&create(), Settled)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(!store
        .measured()
        .iter()
        .any(|outcome| matches!(outcome, MeasuredOutcome::Committed)));
}

#[test]
fn a_mint_needs_both_records() {
    let judged = |first, second| {
        let mut read = 0;
        let agree = mint_records_agree(first, || {
            read += 1;
            second
        });
        (agree, read)
    };
    assert_eq!(judged(true, true), (true, 1));
    assert_eq!(judged(true, false), (false, 1));
    assert_eq!(judged(false, true), (false, 0));
}
