use super::{ExpectedDebtGroups, RetirementReceipt, Seal};
use cma_sandbox_ops::outbox_shared_values::{DebtRef, ExpectedDebtGroup};
use layer2_core::{CompensationDebtKind, DeterministicKeyTree, SandboxId, SubjectId};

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
    let key = DeterministicKeyTree::new("sbx_home_release", "fixture-retirement", FENCE)
        .compensation_debt_key(kind);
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
