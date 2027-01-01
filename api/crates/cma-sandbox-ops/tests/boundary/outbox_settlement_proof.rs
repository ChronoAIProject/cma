//! Whether a stored debt is settled, read through one real session.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_debt_transaction::DebtSession;
use cma_sandbox_ops::home_retirement::native_retirement_cleanup;
use cma_sandbox_ops::outbox_records::fields::encode;
use cma_sandbox_ops::outbox_records::home_state::{HomeReleaseFinality, HomeReleaseTarget};
use cma_sandbox_ops::outbox_records::identity::{DebtOriginExt as _, DebtOriginStorageExt as _};
use cma_sandbox_ops::outbox_records::payable_mint::reference_payable_mint;
use cma_sandbox_ops::outbox_records::settlement::{
    check_owner, check_retirement_groups, reference_settled,
};
use cma_sandbox_ops::outbox_records::stored_identity::RowChecks;
use cma_sandbox_ops::outbox_records::PendingIntent;
use cma_sandbox_ops::outbox_shared_values::{
    CredentialTarget, ExpectedDebtGroup, ExpectedDebtGroups, Origin, RetirementNoEffectProof,
    SettlementGate,
};
use cma_types::{CompensationDebtKind, SubjectId};
use mongodb::{ClientSession, Collection};
use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};

use super::home_retirement::attachment;
use super::outbox_record_storage::{confirmed, detail, origin, own};
use super::scripted_server::{found, server, Commands};

const CHECKS: RowChecks = RowChecks {
    supplemental_key: |_| Ok(None),
    mint_name: |_| true,
};

fn guard() -> Origin {
    origin(own(), "create", 3)
}

fn retire() -> Origin {
    origin(own(), "retire", 5)
}

fn mint(provider: &str) -> CredentialTarget {
    CredentialTarget::Mint {
        mint_op_id: guard().key_tree().credential_issuance_key().as_str().into(),
        provider_identity: provider.into(),
        request_digest: "a".repeat(64),
    }
}

/// A debt with its own key, as the writer stores it.
fn debt(origin: &Origin, kind: CompensationDebtKind, payload: Document, status: &str) -> Document {
    let mut row = origin.envelope(kind).unwrap();
    row.extend(doc! {
        "payload": payload, "source_guard": Bson::Null, "status": status,
        "created_at_ms": 1_i64, "next_attempt_at_ms": 1_i64, "attempts": 0_i64,
    });
    if status == "settled" {
        row.insert(
            "settlement",
            doc! {"at_ms": 9_i64, "evidence_id": "evidence"},
        );
    }
    row
}

fn credentials(targets: &[CredentialTarget]) -> Document {
    doc! {"targets": bson::serialize_to_bson(&targets).unwrap()}
}

/// The credential debt of the retirement. It pays the mint of the guard.
fn successor(status: &str) -> Document {
    let mut row = debt(
        &retire(),
        CredentialRevoke,
        credentials(&[mint("provider")]),
        status,
    );
    row.insert("source_guard", guard().debt_key(CredentialRevoke));
    row
}

/// The guard of a mint, ended in this way.
fn ended(resolution: &GuardResolution, recorded: bool) -> Document {
    let key = guard().key_tree().credential_issuance_key();
    let payload = doc! {"mint_op_id": key.as_str()};
    let mut row = debt(&guard(), CredentialRevoke, payload, "settled");
    row.remove("settlement");
    row.insert("guard_resolution", encode(resolution).unwrap());
    if recorded {
        let request = doc! {"provider_identity": "provider", "request_digest": "a".repeat(64)};
        row.insert("prepared", request);
    }
    row
}

fn link(op_id: &str) -> RetireLink {
    RetireLink {
        op_id: op_id.into(),
        fence: 5,
    }
}

/// These rows, and a session that is inside a transaction.
async fn opened(rows: Vec<Document>) -> (Collection<Document>, ClientSession, Commands) {
    let (client, commands) = server(move |_, command| {
        let filter = command.get_document("filter").unwrap();
        let (field, value) = filter.iter().next().unwrap();
        found(
            rows.iter()
                .filter(|row| row.get(field) == Some(value))
                .cloned(),
        )
    })
    .await;
    let rows = client.database("fixture").collection("outbox_debts");
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    (rows, session, commands)
}

/// The answer for the first row, and the keys that were read for it.
async fn settled(rows: &[Document], retirement: Option<&Origin>) -> (bool, Vec<String>) {
    let (debts, mut session, commands) = opened(rows.to_vec()).await;
    let mut debts = DebtSession::new(&debts, &mut session);
    let answer = reference_settled(&mut debts, &rows[0], retirement, CHECKS).await;
    (answer.unwrap(), keys(&commands))
}

fn keys(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let first = commands[..].first().cloned();
    for command in commands.iter() {
        assert_eq!(command.keys().next().unwrap(), "find");
        let first = first.as_ref().unwrap();
        assert_eq!(command.get("lsid"), first.get("lsid"));
        assert_eq!(command.get("txnNumber"), first.get("txnNumber"));
        assert!(!command.get_bool("autocommit").unwrap());
    }
    let filters = commands.iter().map(|c| c.get_document("filter").unwrap());
    filters
        .map(|filter| filter.values().next().unwrap().as_str().unwrap().into())
        .collect()
}

#[tokio::test]
async fn a_debt_is_settled_only_with_its_own_proof() {
    let credential = |status: &str| {
        debt(
            &retire(),
            CredentialRevoke,
            credentials(&[mint("p")]),
            status,
        )
    };
    let with = |mut row: Document, field: &str, value: Bson| {
        let settlement = row.get_document_mut("settlement").unwrap();
        settlement.insert(field, value);
        row
    };
    let own = credential("settled");
    assert_eq!(settled(&[own.clone()], None).await, (true, vec![]));
    for open in ["pending", "dead_letter"] {
        assert_eq!(settled(&[credential(open)], None).await, (false, vec![]));
    }
    let mut unproved = own.clone();
    unproved.remove("settlement");
    assert!(!settled(&[unproved], None).await.0);
    // A credential names no proof of a Home, and a damaged payload is settled by nothing.
    for field in ["reservation_finality", "home_group_finality"] {
        assert!(
            !settled(&[with(own.clone(), field, Bson::Null)], None)
                .await
                .0
        );
    }
    let mut damaged = own.clone();
    damaged.insert("payload", doc! {"targets": "damaged"});
    assert!(!settled(&[damaged], None).await.0);

    // A group of Homes needs the proof of each one, under the evidence of the first.
    let reservation = native_retirement_cleanup(&attachment()).unwrap();
    let targets = vec![
        HomeReleaseTarget::Reservation(Box::new(reservation.clone())),
        HomeReleaseTarget::Confirmed(Box::new(confirmed("volume"))),
    ];
    let proofs = [
        HomeReleaseFinality {
            target: targets[0].clone(),
            evidence_id: "evidence".into(),
            dispatched: None,
            observed: Some(reservation),
        },
        HomeReleaseFinality {
            target: targets[1].clone(),
            evidence_id: "absence".into(),
            dispatched: None,
            observed: None,
        },
    ];
    let intent = PendingIntent::HomeReleaseGroup(targets);
    let (kind, payload) = intent.immutable_payload(&retire()).unwrap();
    let home = debt(&retire(), kind, payload, "settled");
    let proved = |proofs: &[HomeReleaseFinality]| {
        let proofs = bson::serialize_to_bson(proofs).unwrap();
        with(home.clone(), "home_group_finality", proofs)
    };
    assert!(settled(&[proved(&proofs)], None).await.0);
    assert!(!settled(&[home.clone()], None).await.0);
    assert!(!settled(&[proved(&proofs[..1])], None).await.0);
    let other = with(proved(&proofs), "evidence_id", "absence".into());
    assert!(!settled(&[other], None).await.0);

    // A row under another key is refused before anything is read.
    let mut moved = own;
    moved.insert("_id", "other");
    let (debts, mut session, commands) = opened(vec![]).await;
    let mut debts = DebtSession::new(&debts, &mut session);
    let refused = reference_settled(&mut debts, &moved, None, CHECKS).await;
    assert_eq!(detail(refused), "stored debt envelope");
    assert_eq!(keys(&commands), Vec::<String>::new());
}

#[tokio::test]
async fn a_guard_is_settled_by_its_own_end() {
    // Without a request there is nothing to pay. A link must name the asking retirement.
    let never = |link: Option<RetireLink>| {
        ended(
            &GuardResolution::DispatchNeverReserved { retirement: link },
            false,
        )
    };
    let (retire, other) = (retire(), origin(own(), "other", 5));
    for (row, retirement, expected) in [
        (never(None), None, true),
        (never(None), Some(&retire), true),
        (never(Some(link("retire"))), None, true),
        (never(Some(link("retire"))), Some(&retire), true),
        (never(Some(link("retire"))), Some(&other), false),
        (never(Some(link(""))), None, false),
    ] {
        assert_eq!(settled(&[row], retirement).await, (expected, vec![]));
    }
    // After a rollback the guard itself is the debt.
    let rolled_back = ended(&GuardResolution::RollbackActivated, true);
    assert!(!settled(&[rolled_back.clone()], None).await.0);
    let mut paid = rolled_back;
    paid.insert(
        "settlement",
        doc! {"at_ms": 9_i64, "evidence_id": "evidence"},
    );
    assert!(settled(&[paid], None).await.0);
    // A cleared guard without a successor proves nothing.
    let cleared = ended(&GuardResolution::GuardClearedOnSuccess, true);
    assert_eq!(settled(&[cleared], None).await, (false, vec![]));
}

#[tokio::test]
async fn a_handed_over_guard_is_settled_by_its_successor() {
    let successor_key = retire().debt_key(CredentialRevoke);
    let transferred = |op_id: &str| {
        ended(
            &GuardResolution::TransferredTo {
                retirement: link(op_id),
                successor_key: successor_key.clone(),
            },
            true,
        )
    };
    let mut cleared = ended(&GuardResolution::GuardClearedOnSuccess, true);
    cleared.insert(
        "retirement_successor",
        doc! {"key": &successor_key, "retirement": encode(&link("retire")).unwrap()},
    );
    let (retire, other) = (retire(), origin(own(), "other", 5));
    let read = vec![successor_key.clone()];
    for guard in [transferred("retire"), cleared] {
        let answer = |successor: Option<Document>, retirement| {
            let rows: Vec<_> = [Some(guard.clone()), successor]
                .into_iter()
                .flatten()
                .collect();
            async move { settled(&rows, retirement).await }
        };
        let paid = Some(successor("settled"));
        assert_eq!(answer(paid.clone(), None).await, (true, read.clone()));
        assert_eq!(
            answer(paid.clone(), Some(&retire)).await,
            (true, read.clone())
        );
        assert_eq!(answer(paid, Some(&other)).await, (false, read.clone()));
        let open = Some(successor("pending"));
        assert_eq!(answer(open, None).await, (false, read.clone()));
        assert_eq!(answer(None, None).await, (false, read.clone()));
    }
    let foreign = [transferred("other"), successor("settled")];
    assert_eq!(settled(&foreign, None).await, (false, read));

    // The successor itself counts only while its guard leads to it.
    let source = vec![guard().debt_key(CredentialRevoke)];
    let own = [successor("settled"), transferred("retire")];
    assert_eq!(settled(&own, None).await, (true, source.clone()));
    let own = [successor("settled"), transferred("other")];
    assert_eq!(settled(&own, None).await, (false, source.clone()));
    assert_eq!(settled(&own[..1], None).await, (false, source));
}

#[tokio::test]
async fn a_retirement_counts_every_sealed_reference() {
    let retire = retire();
    let groups = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts {
            debts: vec![
                retire.reference(CredentialRevoke),
                guard().reference(CredentialRevoke),
            ],
        },
        channel: ExpectedDebtGroup::NoEffect {
            evidence_id: "channel".into(),
        },
        home: ExpectedDebtGroup::Debts {
            debts: vec![retire.reference(HomeStorageRelease)],
        },
    };
    let claim = RetirementNoEffectProof {
        evidence_id: "channel".into(),
        kind: ChannelUnbind,
        owner_id: retire.owner_id.clone(),
        sandbox_id: retire.sandbox_id.clone(),
        op_id: retire.op_id.clone(),
        origin_fence: retire.op_fence,
    };
    let parent = |groups: &ExpectedDebtGroups, claims: &[RetirementNoEffectProof]| {
        doc! {
            "retirement_expected_debt_groups": encode(groups).unwrap(),
            "retirement_no_effect_proofs": bson::serialize_to_bson(claims).unwrap(),
        }
    };
    let check = |rows: Vec<Document>, parent: Document, expected: ExpectedDebtGroups| {
        let retire = retire.clone();
        async move {
            let (debts, mut session, commands) = opened(rows).await;
            let mut debts = DebtSession::new(&debts, &mut session);
            let gate =
                check_retirement_groups(&mut debts, &retire, &parent, &expected, CHECKS).await;
            (gate, keys(&commands))
        }
    };
    let gate = |missing: &[&str], unresolved: &[&str]| SettlementGate {
        missing: missing.iter().map(|key| key.to_string()).collect(),
        unresolved: unresolved.iter().map(|key| key.to_string()).collect(),
    };
    let sealed = parent(&groups, &[claim.clone()]);
    let own = retire.debt_key(CredentialRevoke);
    let source = guard().debt_key(CredentialRevoke);
    let home = retire.debt_key(HomeStorageRelease);
    let paid = debt(
        &retire,
        CredentialRevoke,
        credentials(&[mint("p")]),
        "settled",
    );

    // One is paid, an earlier debt is still pending, and the Home is missing.
    let pending = debt(
        &guard(),
        CredentialRevoke,
        credentials(&[mint("p")]),
        "pending",
    );
    let rows = vec![paid, pending];
    let (answer, read) = check(rows.clone(), sealed.clone(), groups.clone()).await;
    assert_eq!(answer.unwrap(), gate(&[&home], &[&source]));
    assert_eq!(read, [own, source.clone(), home.clone()]);
    // An earlier settled reference counts, even when its operation differs.
    let mut paid = rows.clone();
    paid[1].insert("status", "settled");
    paid[1].insert("settlement", doc! {"at_ms": 9_i64, "evidence_id": "evidence"});
    let (answer, _) = check(paid, sealed.clone(), groups.clone()).await;
    assert_eq!(answer.unwrap(), gate(&[&home], &[]));

    // Another seal, a wrong claim, an empty group or a wrong key proves nothing.
    let refused = |result: Result<SettlementGate, WriterError>| detail(result);
    let mut other = groups.clone();
    other.channel = ExpectedDebtGroup::NoEffect {
        evidence_id: "other".into(),
    };
    let (answer, read) = check(rows.clone(), sealed.clone(), other).await;
    assert!(matches!(answer, Err(WriterError::DuplicateConflict)));
    assert_eq!(read, Vec::<String>::new());
    let missing = doc! {};
    let (answer, _) = check(rows.clone(), missing, groups.clone()).await;
    assert_eq!(refused(answer), "missing sealed retirement debt groups");
    let wrong = RetirementNoEffectProof {
        op_id: "other".into(),
        ..claim.clone()
    };
    let (answer, _) = check(rows.clone(), parent(&groups, &[wrong]), groups.clone()).await;
    let open = answer.unwrap();
    assert!(!open.unresolved.is_empty() && open != gate(&[&home], &[&source]));
    let mut empty = groups.clone();
    empty.home = ExpectedDebtGroup::Debts { debts: vec![] };
    let (answer, _) = check(rows.clone(), parent(&empty, &[claim.clone()]), empty).await;
    assert_eq!(refused(answer), "empty retirement group");
    let mut named = groups;
    let mut reference = retire.reference(HomeStorageRelease);
    reference.key = "short".into();
    named.home = ExpectedDebtGroup::Debts {
        debts: vec![reference],
    };
    let (answer, _) = check(rows, parent(&named, &[claim]), named).await;
    assert_eq!(refused(answer), "retirement debt reference");
}

#[tokio::test]
async fn an_owner_gate_reads_every_debt_in_one_session() {
    let paid = successor("settled");
    let guard_row = ended(
        &GuardResolution::TransferredTo {
            retirement: link("retire"),
            successor_key: retire().debt_key(CredentialRevoke),
        },
        true,
    );
    let channel = debt(&retire(), ChannelUnbind, doc! {"targets": []}, "pending");
    let (debts, mut session, commands) = opened(vec![paid, guard_row, channel]).await;
    let mut debts = DebtSession::new(&debts, &mut session);
    let gate = check_owner(&mut debts, &SubjectId::new("owner"), CHECKS).await;
    let open = retire().debt_key(ChannelUnbind);
    assert_eq!(
        gate.unwrap(),
        SettlementGate {
            missing: vec![],
            unresolved: vec![open],
        }
    );
    // The list, then for each row the one it is linked with.
    let (own, source) = (
        retire().debt_key(CredentialRevoke),
        guard().debt_key(CredentialRevoke),
    );
    assert_eq!(keys(&commands), ["owner".to_owned(), source, own]);

    commands.lock().unwrap().clear();
    let refused = check_owner(&mut debts, &SubjectId::new(""), CHECKS).await;
    assert!(refused.is_err());
    assert!(commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_mint_is_payable_only_in_its_own_debt() {
    let transferred = ended(
        &GuardResolution::TransferredTo {
            retirement: link("retire"),
            successor_key: retire().debt_key(CredentialRevoke),
        },
        true,
    );
    let (retire, other) = (retire(), origin(own(), "other", 5));
    let source = guard().debt_key(CredentialRevoke);
    for (status, retirement, target, expected, reads) in [
        ("pending", &retire, mint("provider"), true, 1),
        ("settled", &retire, mint("provider"), true, 1),
        ("dead_letter", &retire, mint("provider"), false, 0),
        ("pending", &other, mint("provider"), false, 0),
        ("pending", &retire, mint("other"), false, 1),
    ] {
        let row = successor(status);
        let (debts, mut session, commands) = opened(vec![transferred.clone()]).await;
        let mut debts = DebtSession::new(&debts, &mut session);
        let answer = reference_payable_mint(&mut debts, &row, retirement, &target, CHECKS).await;
        assert_eq!(answer.unwrap(), expected, "{status}");
        assert_eq!(keys(&commands), vec![source.clone(); reads], "{status}");
    }
    let key = CredentialTarget::Key {
        provider_identity: "provider".into(),
        provider_key_id: "key".into(),
    };
    let row = successor("pending");
    let (debts, mut session, _) = opened(vec![transferred]).await;
    let mut debts = DebtSession::new(&debts, &mut session);
    let refused = reference_payable_mint(&mut debts, &row, &retire, &key, CHECKS).await;
    assert_eq!(detail(refused), "payable mint target");
}

#[tokio::test]
async fn expiry_requires_the_exact_sealed_key_and_elapsed_window() {
    let owner = retire();
    let key = CredentialTarget::Key {
        provider_identity: "a".repeat(64),
        provider_key_id: "provider-key".into(),
    };
    let mut row = debt(&owner, CredentialRevoke, credentials(&[key.clone()]), "settled");
    let target = bson::serialize_to_document(&key).unwrap();
    let issuance = doc! {
        "mint_op_id": "mint_one", "request_digest": "d".repeat(64), "generation": 2_i64,
    };
    row.insert("credential_issuance_authority", doc! {
        "owner_id": owner.owner_id.as_str(), "sandbox_id": owner.sandbox_id.as_str(),
        "targets": [{"target": &target, "issuance": &issuance}],
    });
    let receipt = doc! {
        "key": &target, "issuance": &issuance, "expiry_upper_bound_ms": 1_i64,
        "observed_at_ms": 1_i64,
    };
    let evidence = "credential-expiry:00000000-0000-4000-8000-000000000001";
    let proof = doc! {"evidence_id": evidence, "at_ms": 3_900_001_i64, "credential_expiry": &receipt};
    row.insert("settlement", proof.clone());
    assert!(settled(&[row.clone()], None).await.0);

    let mut early = proof.clone();
    early.insert("at_ms", 3_900_000_i64);
    let mut wrong = proof.clone();
    wrong
        .get_document_mut("credential_expiry")
        .unwrap()
        .get_document_mut("key")
        .unwrap()
        .insert("provider_key_id", "different");
    let mut missing = proof.clone();
    missing.remove("credential_expiry");
    let mut mislabelled = proof.clone();
    mislabelled.insert("evidence_id", "ordinary");
    for invalid in [early, wrong, missing, mislabelled] {
        row.insert("settlement", invalid);
        assert!(!settled(&[row.clone()], None).await.0);
    }
}
