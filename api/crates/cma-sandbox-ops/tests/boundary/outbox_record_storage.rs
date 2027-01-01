//! Real stored records through their readers, writers and Home evidence.

use super::home_retirement::attachment;
use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_sandbox_ops::home_retirement::native_retirement_cleanup;
use cma_sandbox_ops::outbox_records::{
    fence,
    fields::{decode, encode},
    home_state::{
        valid_home_group_finality, DispatchedHome, HomeReleaseFinality, HomeReleaseTarget,
        HomeTarget,
    },
    identity::{validate_migrated_home, DebtOriginExt, DebtOriginStorageExt},
    kind, native_origin, origin_identity, prepared,
    row_state::{decode_payload, linked_guard_matches, validate_state},
    DebtPayload, PendingIntent,
};
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementResourceKind;
use cma_sandbox_ops::outbox_rules::AttemptError;
use cma_sandbox_ops::outbox_shared_values::{
    CredentialTarget, DebtResource, Origin, PoolClaimCleanupPayload, UnbindTarget,
};
use cma_types::{AgentId, CompensationDebtKind, SandboxId, SubjectId, WorkspaceId};
use layer3_adapter::{
    provider_request_digest, HomeDeleteReceipt, HomeFinalityReceipt, HomeVolumeMode,
    HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope,
};
use mongodb::bson::{doc, Bson, Document};
use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup};

pub(super) fn origin(resource: DebtResource, op_id: &str, op_fence: u64) -> Origin {
    Origin {
        resource,
        op_id: op_id.into(),
        sandbox_id: SandboxId("sandbox".into()),
        owner_id: SubjectId::new("owner"),
        op_fence,
        write_fence: op_fence,
    }
}

pub(super) fn own() -> DebtResource {
    DebtResource::Sandbox(SandboxId("sandbox".into()))
}

pub(super) fn detail<T: std::fmt::Debug>(result: Result<T, WriterError>) -> &'static str {
    match result {
        Err(WriterError::Invalid(detail)) => detail,
        other => panic!("{other:?}"),
    }
}

fn request(volume: &str, scope: Option<HomeVolumeScope>) -> HomeVolumeRequest {
    HomeVolumeRequest {
        volume_id: volume.into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 1,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
        scope,
    }
}

fn receipt(request: &HomeVolumeRequest) -> HomeVolumeReceipt {
    HomeVolumeReceipt {
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: format!("{}-storage", request.volume_id),
        storage_generation: format!("{}-generation", request.volume_id),
        native_authority: None,
    }
}

pub(super) fn confirmed(volume: &str) -> HomeTarget {
    let home = request(volume, None);
    let receipt = receipt(&home);
    HomeTarget {
        allocation_id: receipt.storage_reference.clone(),
        allocation_uid: receipt.storage_generation.clone(),
        home,
        receipt: Some(receipt),
    }
}

fn dispatched(volume: &str) -> DispatchedHome {
    let scope = HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["namespace", "default"]);
    DispatchedHome {
        request: request(volume, Some(scope.unwrap())),
        operation_id: "create".into(),
        origin_fence: 3,
        runtime_generation: 1,
    }
}

/// The receipt that the provider leaves for the delete of one original Home.
fn finality(home: &DispatchedHome, delete_operation: &str) -> HomeFinalityReceipt {
    let delete: HomeDeleteReceipt = decode(&doc! {
        "original": {
            "provider_scope": home.request.scope.as_ref().unwrap().as_str(),
            "home": {
                "request": encode(&home.request).unwrap(),
                "receipt": encode(&receipt(&home.request)).unwrap(),
            },
            "operation_id": &home.operation_id,
            "creation_resource_version": "1",
            "creation_response_sha256": "a".repeat(64),
        },
        "operation_id": delete_operation,
        "resource_version": "2",
        "response_sha256": "b".repeat(64),
    })
    .unwrap();
    let absence = ("cma.namespaced-home-claim-absence.v1", &delete, 404_u16);
    decode(&doc! {
        "delete": encode(&delete).unwrap(),
        "claim_absence_observation_sha256": provider_request_digest(&absence).unwrap(),
        "cleanup_scope": "namespaced_claim",
    })
    .unwrap()
}

#[test]
fn only_a_damaged_payload_cannot_be_read() {
    let reservation = native_retirement_cleanup(&attachment()).unwrap();
    for payload in [
        DebtPayload::Credentials(Vec::new()),
        DebtPayload::Channels(Vec::new()),
        DebtPayload::Home(Box::new(confirmed("volume"))),
        DebtPayload::HomeReservation(Box::new(reservation)),
        DebtPayload::HomeGroup(Vec::new()),
        DebtPayload::MigratedCredential {
            mint: None,
            key_ids: Vec::new(),
            unobserved: true,
        },
        DebtPayload::MigratedHome(Document::new()),
        DebtPayload::PoolClaimCleanup(Box::new(PoolClaimCleanupPayload {
            claim_key: "claim-key".into(),
            pool_id: "pool".into(),
            claim_name: "claim".into(),
            sandbox_id: "sandbox".into(),
            is_prepared_refill: false,
            claim_uid: None,
            last_known_sandbox_name: None,
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        })),
    ] {
        assert!(payload.is_readable(), "{payload:?}");
    }
    assert!(!DebtPayload::Invalid(AttemptError::InvalidPayload).is_readable());
}

#[test]
fn a_damaged_mint_request_or_fence_is_refused() {
    assert_eq!(prepared(&doc! {}).unwrap(), None);
    let digest = "a".repeat(64);
    let stored = |provider: &str, digest: &str| doc! {"prepared": {"provider_identity": provider, "request_digest": digest}};
    let read = prepared(&stored("provider", &digest)).unwrap().unwrap();
    assert_eq!(read.provider_identity, "provider");
    assert_eq!(read.request_digest, digest);
    assert_eq!(
        detail(prepared(&stored(" ", "short"))),
        "empty or malformed identity"
    );
    assert_eq!(
        detail(prepared(&stored("provider", "short"))),
        "prepared mint digest"
    );
    for damaged in [
        doc! {"prepared": "text"},
        doc! {"prepared": {"provider_identity": "provider"}},
    ] {
        assert!(prepared(&damaged).is_err());
    }

    assert_eq!(fence(&doc! {"op_fence": 7_i64}).unwrap(), 7);
    assert_eq!(
        detail(fence(&doc! {"op_fence": -1_i64})),
        "stored origin fence"
    );
    assert!(fence(&doc! {"op_fence": "7"}).is_err());
    assert!(fence(&doc! {}).is_err());
}

#[test]
fn a_stored_origin_keeps_its_resource_and_kind() {
    let sandbox = origin(own(), "create", 3);
    let workspace = origin(
        DebtResource::Workspace(WorkspaceId("sandbox".into())),
        "create",
        3,
    );
    let agent = origin(DebtResource::Agent(AgentId("sandbox".into())), "create", 3);
    for (origin, expected) in [
        (&sandbox, RetirementResourceKind::Sandbox),
        (&workspace, RetirementResourceKind::Workspace),
        (&agent, RetirementResourceKind::Agent),
    ] {
        let row = origin.envelope(CredentialRevoke).unwrap();
        assert_eq!(native_origin(&row).unwrap().as_ref(), Some(origin));
        let identity = origin_identity(origin);
        assert_eq!(identity.kind, expected);
        assert_eq!(
            (identity.resource, identity.sandbox, identity.owner),
            ("sandbox", "sandbox", "owner")
        );
    }
    // A Workspace or an Agent with the text and the right keys is still no mint guard.
    let guard = |origin: &Origin| {
        let key = origin.key_tree().credential_issuance_key();
        doc! {"mint_op_id": key.as_str()}
    };
    assert!(sandbox.mint_guard_key(&guard(&sandbox)).is_some());
    assert!(workspace.mint_guard_key(&guard(&workspace)).is_none());
    assert!(agent.mint_guard_key(&guard(&agent)).is_none());

    let other = origin(
        DebtResource::Sandbox(SandboxId("other".into())),
        "create",
        3,
    );
    assert_eq!(detail(other.validate()), "origin lineage");
    let mut row = sandbox.envelope(CredentialRevoke).unwrap();
    row.insert("resource_kind", "home");
    assert_eq!(detail(native_origin(&row)), "stored resource kind");

    for expected in [
        CredentialRevoke,
        ChannelUnbind,
        HomeStorageRelease,
        PoolClaimCleanup,
    ] {
        assert_eq!(kind(&doc! {"kind": expected.as_str()}).unwrap(), expected);
    }
    assert_eq!(detail(kind(&doc! {"kind": "other"})), "stored debt kind");
}

#[test]
fn each_intent_is_stored_and_read_back_under_its_kind() {
    let origin = origin(own(), "retire", 5);
    let reservation = native_retirement_cleanup(&attachment()).unwrap();
    let credential = CredentialTarget::Key {
        provider_identity: "provider".into(),
        provider_key_id: "key".into(),
    };
    let channel = UnbindTarget {
        channel_id: "channel".into(),
        connection_ref: "connection".into(),
        binding_id: "binding".into(),
        version: 2,
    };
    let home = confirmed("volume");
    let group = vec![
        HomeReleaseTarget::Reservation(Box::new(reservation.clone())),
        HomeReleaseTarget::Confirmed(Box::new(home.clone())),
    ];
    for (intent, expected, field) in [
        (
            PendingIntent::CredentialRevoke(vec![credential]),
            CredentialRevoke,
            "targets",
        ),
        (
            PendingIntent::ChannelUnbind(vec![channel]),
            ChannelUnbind,
            "targets",
        ),
        (
            PendingIntent::HomeStorageRelease(Box::new(home)),
            HomeStorageRelease,
            "allocation_id",
        ),
        (
            PendingIntent::HomeReservationRelease(Box::new(reservation)),
            HomeStorageRelease,
            "reservation",
        ),
        (
            PendingIntent::HomeReleaseGroup(group),
            HomeStorageRelease,
            "targets",
        ),
    ] {
        let (kind, payload) = intent.immutable_payload(&origin).unwrap();
        assert_eq!(kind, expected);
        assert!(payload.contains_key(field), "{payload:?}");
        let mut row = origin.envelope(kind).unwrap();
        row.extend(doc! {"status": "pending", "payload": payload});
        let read = decode_payload(&row, kind, Some(&origin)).unwrap();
        let stored = match intent.validated(&origin).unwrap() {
            PendingIntent::CredentialRevoke(targets) => DebtPayload::Credentials(targets),
            PendingIntent::ChannelUnbind(targets) => DebtPayload::Channels(targets),
            PendingIntent::HomeStorageRelease(home) => DebtPayload::Home(home),
            PendingIntent::HomeReservationRelease(home) => DebtPayload::HomeReservation(home),
            PendingIntent::HomeReleaseGroup(targets) => DebtPayload::HomeGroup(targets),
        };
        assert_eq!(read, stored);
    }
    let workspace = Origin {
        resource: DebtResource::Workspace(WorkspaceId("workspace".into())),
        ..origin
    };
    let intent = PendingIntent::HomeStorageRelease(Box::new(confirmed("volume")));
    assert_eq!(
        detail(intent.immutable_payload(&workspace)),
        "debt kind for origin resource"
    );
}

#[test]
fn each_stored_status_keeps_its_phase() {
    let origin = origin(own(), "create", 3);
    let state = |kind, status: &str, more: Document| {
        let mut row = doc! {"status": status, "payload": {"targets": []}};
        row.extend(more);
        validate_state(&row, kind, Some(&origin))
    };
    let phase = "stored debt phase and resolution";
    let settlement = "settlement outside terminal debt phase";
    for (status, bare, settled) in [
        ("guard_pending", Some(phase), Some(settlement)),
        ("pending", None, Some(settlement)),
        ("settled", None, None),
        ("dead_letter", None, Some(settlement)),
    ] {
        for (more, expected) in [
            (doc! {}, bare),
            (doc! {"settlement": {"evidence_id": "evidence"}}, settled),
        ] {
            match (state(ChannelUnbind, status, more), expected) {
                (Ok(()), None) => {}
                (result, Some(expected)) => assert_eq!(detail(result), expected, "{status}"),
                (result, None) => panic!("{status}: {result:?}"),
            }
        }
    }
    let key = origin.key_tree().credential_issuance_key();
    let guard = doc! {"payload": {"mint_op_id": key.as_str()}};
    assert!(state(CredentialRevoke, "guard_pending", guard.clone()).is_ok());
    for status in ["pending", "settled", "dead_letter"] {
        assert!(state(CredentialRevoke, status, guard.clone()).is_err());
    }
    // A Pool cleanup ends only with its settlement.
    assert!(state(PoolClaimCleanup, "pending", doc! {}).is_ok());
    assert!(state(PoolClaimCleanup, "settled", doc! {}).is_err());
    assert!(state(PoolClaimCleanup, "settled", doc! {"settlement": {}}).is_ok());
}

#[test]
fn a_guard_is_linked_only_to_its_own_successor() {
    let (from, to) = (origin(own(), "create", 3), origin(own(), "retire", 5));
    let (digest, mint) = ("a".repeat(64), from.key_tree().credential_issuance_key());
    let link = |op_id: &str| RetireLink {
        op_id: op_id.into(),
        fence: 5,
    };
    let successor_key = to.debt_key(CredentialRevoke);
    let source = |resolution: GuardResolution| {
        let mut row = from.envelope(CredentialRevoke).unwrap();
        row.extend(doc! {
            "status": "settled", "payload": {"mint_op_id": mint.as_str()},
            "prepared": {"provider_identity": "provider", "request_digest": &digest},
            "guard_resolution": encode(&resolution).unwrap(),
        });
        row
    };
    let transferred = |op_id: &str, successor_key: &str| {
        source(GuardResolution::TransferredTo {
            retirement: link(op_id),
            successor_key: successor_key.into(),
        })
    };
    let successor = |guard: &str, digest: &str| {
        let mut row = to.envelope(CredentialRevoke).unwrap();
        row.extend(doc! {
            "status": "pending", "source_guard": guard,
            "payload": {"targets": [{
                "kind": "mint", "mint_op_id": mint.as_str(),
                "provider_identity": "provider", "request_digest": digest,
            }]},
        });
        row
    };
    let source_key = from.debt_key(CredentialRevoke);
    let good = successor(&source_key, &digest);
    let linked = |source: &Document, successor: &Document| {
        linked_guard_matches(source, successor, |_| Ok(())).unwrap()
    };
    let own = transferred("retire", &successor_key);
    assert!(linked(&own, &good));
    assert!(!linked(&transferred("retire", &source_key), &good));
    assert!(!linked(&transferred("other", &successor_key), &good));
    assert!(!linked(&own, &successor(&successor_key, &digest)));
    // The successor does not hold the mint of the guard.
    assert!(!linked(&own, &successor(&source_key, &"b".repeat(64))));
    assert!(!linked(&good, &own));

    let mut cleared = source(GuardResolution::GuardClearedOnSuccess);
    assert!(!linked(&cleared, &good));
    for (key, op_id, expected) in [
        (&successor_key, "retire", true),
        (&source_key, "retire", false),
        (&successor_key, "other", false),
    ] {
        cleared.insert(
            "retirement_successor",
            doc! {"key": key, "retirement": encode(&link(op_id)).unwrap()},
        );
        assert_eq!(linked(&cleared, &good), expected);
    }

    // Both rows pass the identity check first, the source before the successor.
    for refused in [&source_key, &successor_key] {
        let seen = std::cell::RefCell::new(Vec::new());
        let result = linked_guard_matches(&own, &good, |row| {
            seen.borrow_mut()
                .push(row.get_str("_id").unwrap().to_owned());
            if row.get_str("_id").unwrap() == refused {
                return Err(WriterError::Invalid("stored identity"));
            }
            Ok(())
        });
        assert_eq!(detail(result), "stored identity");
        assert_eq!(seen.borrow().last(), Some(refused));
        assert_eq!(seen.borrow()[0], source_key);
    }
}

#[test]
fn a_home_group_ends_only_with_the_proof_of_each_original_home() {
    let reservation = native_retirement_cleanup(&attachment()).unwrap();
    let home = dispatched("second");
    let targets = [
        HomeReleaseTarget::Confirmed(Box::new(confirmed("first"))),
        HomeReleaseTarget::Dispatched(Box::new(home.clone())),
        HomeReleaseTarget::Reservation(Box::new(reservation.clone())),
    ];
    let delete = |home: &DispatchedHome, operation: &str| {
        let receipt = finality(home, operation);
        (provider_request_digest(&receipt).unwrap(), receipt)
    };
    let (receipt_id, deleted) = delete(&home, "debt");
    let proofs = [
        HomeReleaseFinality {
            target: targets[0].clone(),
            evidence_id: "absence".into(),
            dispatched: None,
            observed: None,
        },
        HomeReleaseFinality {
            target: targets[1].clone(),
            evidence_id: receipt_id,
            dispatched: Some(Box::new(deleted)),
            observed: None,
        },
        HomeReleaseFinality {
            target: targets[2].clone(),
            evidence_id: "cleanup".into(),
            dispatched: None,
            observed: Some(reservation.clone()),
        },
    ];
    let ends = |proofs: &[HomeReleaseFinality]| valid_home_group_finality("debt", &targets, proofs);
    assert!(ends(&proofs));
    for place in 0..3 {
        assert!(valid_home_group_finality(
            "debt",
            &targets[place..=place],
            &proofs[place..=place]
        ));
        // Neither a missing proof, a surplus one nor two proofs in each other's place.
        let mut missing = proofs.to_vec();
        missing.remove(place);
        assert!(!ends(&missing));
        let mut surplus = proofs.to_vec();
        surplus.push(proofs[place].clone());
        assert!(!ends(&surplus));
        let mut swapped = proofs.to_vec();
        swapped.swap(place, (place + 1) % 3);
        assert!(!ends(&swapped));
        let mut unnamed = proofs.to_vec();
        unnamed[place].evidence_id = " ".into();
        assert!(!ends(&unnamed));
    }
    assert!(!valid_home_group_finality("debt", &[], &[]));
    assert!(!valid_home_group_finality("other", &targets, &proofs));

    let changed = |place: usize, proof: HomeReleaseFinality| {
        let mut group = proofs.to_vec();
        group[place] = proof;
        ends(&group)
    };
    // The same number of proofs, one of them for another Home of the same kind.
    let mut other = confirmed("first");
    other.allocation_uid = "other-generation".into();
    let mut foreign = reservation.clone();
    foreign.claim.as_mut().unwrap().uid = "other".into();
    for (place, target) in [
        (0, HomeReleaseTarget::Confirmed(Box::new(other))),
        (
            1,
            HomeReleaseTarget::Dispatched(Box::new(dispatched("third"))),
        ),
        (2, HomeReleaseTarget::Reservation(Box::new(foreign.clone()))),
    ] {
        let proof = HomeReleaseFinality {
            target,
            ..proofs[place].clone()
        };
        assert!(!changed(place, proof), "{place}");
    }
    // A delete of another debt, of another request or of another create.
    let mut later = home.clone();
    later.operation_id = "later".into();
    for (home, operation) in [
        (&home, "other"),
        (&dispatched("third"), "debt"),
        (&later, "debt"),
    ] {
        let (evidence_id, receipt) = delete(home, operation);
        let proof = HomeReleaseFinality {
            evidence_id,
            dispatched: Some(Box::new(receipt)),
            ..proofs[1].clone()
        };
        assert!(!changed(1, proof), "{operation}");
    }
    for proof in [
        HomeReleaseFinality {
            evidence_id: "c".repeat(64),
            ..proofs[1].clone()
        },
        HomeReleaseFinality {
            dispatched: None,
            ..proofs[1].clone()
        },
        HomeReleaseFinality {
            observed: Some(reservation.clone()),
            ..proofs[1].clone()
        },
    ] {
        assert!(!changed(1, proof));
    }
    for observed in [None, Some(foreign)] {
        let proof = HomeReleaseFinality {
            observed,
            ..proofs[2].clone()
        };
        assert!(!changed(2, proof));
    }
    let proof = HomeReleaseFinality {
        observed: Some(reservation),
        ..proofs[0].clone()
    };
    assert!(!changed(0, proof));
}

const DIFFERENT: &str = "historical home request and receipt identity";

fn migrated(home: Document, request: Document, receipt: Option<Document>) -> Document {
    let mut stored = doc! {"sandbox_id": "sandbox", "volume_id": "volume"};
    stored.extend(request);
    let mut home = home;
    home.insert("request", stored);
    if let Some(receipt) = receipt {
        home.insert("receipt", receipt);
    }
    doc! {"legacy_home": home}
}

fn check(payload: &Document) -> Result<(), WriterError> {
    validate_migrated_home(payload, "sandbox", "owner")
}

#[test]
fn any_recorded_digest_or_full_field_asks_for_the_complete_check() {
    // The bare request cannot pass the complete check, so each refusal shows that it ran.
    let bare = || doc! {"storage_reference": "volume-storage"};
    assert!(check(&migrated(doc! {}, doc! {}, Some(bare()))).is_ok());
    assert!(check(&migrated(doc! {}, doc! {}, None)).is_ok());
    let digest = || doc! {"request_sha256": "a".repeat(64)};
    assert!(check(&migrated(digest(), doc! {}, Some(bare()))).is_err());
    assert!(check(&migrated(doc! {}, digest(), None)).is_err());
    for field in ["volume_id", "storage_generation", "request_sha256"] {
        let mut receipt = bare();
        receipt.insert(
            field,
            if field == "volume_id" {
                "volume".into()
            } else {
                "a".repeat(64)
            },
        );
        assert!(
            check(&migrated(doc! {}, doc! {}, Some(receipt))).is_err(),
            "{field}"
        );
    }

    // With the whole request the digest of each place is compared, and any full field asks for the whole receipt.
    let whole = request("volume", None);
    let stored = encode(&whole).unwrap();
    let digest = doc! {"request_sha256": whole.computed_sha256()};
    assert!(check(&migrated(digest.clone(), stored.clone(), Some(bare()))).is_ok());
    let mut with_digest = stored.clone();
    with_digest.extend(digest.clone());
    assert!(check(&migrated(doc! {}, with_digest, None)).is_ok());
    let full = encode(&receipt(&whole)).unwrap();
    assert!(check(&migrated(doc! {}, stored.clone(), Some(full.clone()))).is_ok());
    for field in ["volume_id", "storage_generation", "request_sha256"] {
        let mut receipt = bare();
        receipt.insert(field, full.get(field).unwrap().clone());
        let payload = migrated(digest.clone(), stored.clone(), Some(receipt));
        assert!(check(&payload).is_err(), "{field}");
    }
}

#[test]
fn every_recorded_copy_of_a_home_identity_agrees() {
    let bare = |field: &str, value: Bson| {
        let mut receipt = doc! {"storage_reference": "reference"};
        receipt.insert(field, value);
        receipt
    };
    for field in [
        "volume_id",
        "storage_reference",
        "storage_generation",
        "scope",
        "request_sha256",
    ] {
        let one = |text: &str| {
            let mut record = Document::new();
            record.insert(field, text);
            record
        };
        // Home and receipt differ although the request between them has no copy.
        if field != "volume_id" {
            let payload = migrated(one("one"), doc! {}, Some(bare(field, "two".into())));
            assert_eq!(detail(check(&payload)), DIFFERENT, "{field}");
        }
        let payload = migrated(doc! {}, one("one"), Some(bare(field, "two".into())));
        assert_eq!(detail(check(&payload)), DIFFERENT, "{field}");
        let payload = migrated(one("one"), one("two"), Some(bare(field, 7.into())));
        assert_eq!(detail(check(&payload)), DIFFERENT, "{field}");
        if field != "storage_reference" {
            let payload = migrated(one("one"), one("one"), Some(bare(field, 7.into())));
            assert_eq!(detail(check(&payload)), "stored string", "{field}");
        }
    }
    // Only an empty scope counts as absent.
    let scope = |value: Bson| {
        let receipt = Some(bare("storage_reference", "reference".into()));
        check(&migrated(
            doc! {"scope": value},
            doc! {"scope": "scope"},
            receipt,
        ))
    };
    assert!(scope(Bson::Null).is_ok());
    assert!(scope("scope".into()).is_ok());
    assert_eq!(detail(scope("other".into())), DIFFERENT);
    let payload = migrated(doc! {"storage_reference": Bson::Null}, doc! {}, None);
    assert_eq!(detail(check(&payload)), "stored string");
}
