use super::{origin, ExpectedDebtGroups, RetirementReceipt, Seal};
use crate::store::outbox_debts::{DebtRef, ExpectedDebtGroup};
use layer2_core::{CompensationDebtKind, SandboxId, SubjectId};

const FENCE: u64 = 7;

fn receipt() -> RetirementReceipt {
    RetirementReceipt {
        sandbox_id: SandboxId("sbx_home_release".into()),
        owner: SubjectId::new("fixture-owner"),
        op_id: "fixture-retirement".into(),
        op_fence: FENCE,
        accepted_at_ms: 1_000,
    }
}

fn unused() -> ExpectedDebtGroup {
    ExpectedDebtGroup::NoEffect {
        evidence_id: "fixture-evidence".into(),
    }
}

fn owns(home: ExpectedDebtGroup, credential: ExpectedDebtGroup) -> bool {
    Seal {
        receipt: receipt(),
        debts: ExpectedDebtGroups {
            credential,
            channel: unused(),
            home,
        },
    }
    .owns_home_release()
}

#[test]
fn only_the_sealed_home_release_is_owned() {
    let kind = CompensationDebtKind::HomeStorageRelease;
    let key = origin(&receipt(), FENCE).debt_key(kind);
    let debt = |key: &str, kind, origin_fence| DebtRef {
        key: key.into(),
        kind,
        origin_fence,
    };
    let group = |debts| ExpectedDebtGroup::Debts { debts };
    let exact = || group(vec![debt(&key, kind, FENCE)]);
    assert!(owns(exact(), unused()));
    let other = debt("another-key", kind, FENCE);
    assert!(owns(
        group(vec![other.clone(), debt(&key, kind, FENCE)]),
        unused()
    ));

    assert!(!owns(unused(), unused()));
    assert!(!owns(group(vec![]), unused()));
    assert!(!owns(group(vec![other]), unused()));
    assert!(!owns(group(vec![debt(&key, kind, FENCE + 1)]), unused()));
    let revoke = CompensationDebtKind::CredentialRevoke;
    assert!(!owns(group(vec![debt(&key, revoke, FENCE)]), unused()));
    assert!(!owns(unused(), exact()));
}

#[test]
fn a_retirement_guard_preserves_the_exact_read_answer() {
    use super::{create_guard_answer, CreateGuard, WriterError};
    use mongodb::{bson::doc, error::Error};

    let key = "fixture-guard".to_owned();
    let row = doc! {"debt_key": &key, "status": "guard_pending"};
    let found = create_guard_answer(key.clone(), Ok(row.clone())).unwrap();
    assert!(matches!(
        found,
        CreateGuard::Stored { debt_key, row: stored } if debt_key == key && stored == row
    ));
    assert!(matches!(
        create_guard_answer(key.clone(), Err(WriterError::Missing)).unwrap(),
        CreateGuard::Missing
    ));
    for refusal in [
        WriterError::Invalid("fixture"),
        WriterError::StaleFence,
        WriterError::Superseded,
        WriterError::DuplicateConflict,
    ] {
        assert!(matches!(
            create_guard_answer(key.clone(), Err(refusal)).unwrap(),
            CreateGuard::Refused
        ));
    }
    let original = Error::custom("fixture read failed");
    let Err(observed) = create_guard_answer(key, Err(WriterError::Mongo(original))) else {
        panic!("the driver error must be returned");
    };
    assert_eq!(observed.get_custom::<&str>(), Some(&"fixture read failed"));
}
