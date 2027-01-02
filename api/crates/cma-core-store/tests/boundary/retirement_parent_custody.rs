use cma_core_store::sandbox_storage::retirement_parent_custody::rules::{
    credential_custody, dispatched_home_history_allows_release, home_history_covers,
    home_release_pending, parent_custody,
    retirement_debt_expectation_valid, retirement_debt_groups_valid, settled_credential, ChangedCustody,
    CredentialCustody, RetirementDebtExpectation, RetirementDebtReference,
};

#[test]
fn settlement_clears_authority_delivery_and_debt_only() {
    let settled = settled_credential(CredentialCustody {
        retained: ("managed", 4),
        delivered: true,
        current: Some("current-key"),
        pending: Some("pending-key"),
        revoke_debt: vec!["old-key", "older-key"],
    });
    assert_eq!(
        settled,
        CredentialCustody {
            retained: ("managed", 4),
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
        }
    );
}

#[test]
fn only_the_unchanged_or_settled_credential_passes() {
    let settle = |_: &&'static str| "settled";
    let equal = |left: &&'static str, right: &&'static str| left == right;
    assert!(credential_custody(&"original", &"original", settle, equal));
    assert!(credential_custody(&"original", &"settled", settle, equal));
    assert!(!credential_custody(&"original", &"new-key", settle, equal));
}

#[test]
fn an_admitted_action_pins_both_parents_lifecycle_and_credential() {
    #[derive(Clone, Copy)]
    struct Parent(&'static str, u64, &'static str);
    let guard = |action: Option<&&'static str>, next: Parent| {
        parent_custody(
            action,
            &Parent("runtime-a", 1, "key-a"),
            &next,
            |action: &&'static str, parent: &Parent| *action == parent.0,
            |left: &Parent, right: &Parent| left.1 == right.1,
            |left: &Parent, right: &Parent| left.2 == right.2,
        )
    };
    let unchanged = Parent("runtime-a", 1, "key-a");
    assert_eq!(guard(Some(&"runtime-a"), unchanged), Ok(()));
    assert_eq!(guard(None, Parent("runtime-b", 2, "key-b")), Ok(()));
    for (action, next) in [
        ("runtime-b", Parent("runtime-b", 1, "key-a")),
        ("runtime-a", Parent("runtime-b", 1, "key-a")),
        ("runtime-a", Parent("runtime-a", 2, "key-a")),
        ("runtime-a", Parent("runtime-a", 1, "key-b")),
    ] {
        assert_eq!(guard(Some(&action), next), Err(ChangedCustody));
    }
}

#[test]
fn home_history_uses_each_payload_until_the_first_match() {
    use std::cell::RefCell;
    for (payloads, expected, count) in [
        (&[][..], false, 0),
        (&[9][..], true, 1),
        (&[0, 1, 2][..], false, 3),
        (&[9, 1, 2][..], true, 1),
        (&[0, 1, 9][..], true, 3),
    ] {
        let visited = RefCell::new(Vec::new());
        let covered = home_history_covers(payloads, &9, |row, target| {
            visited.borrow_mut().push(*row);
            row == target
        });
        assert_eq!(covered, expected);
        assert_eq!(&*visited.borrow(), &payloads[..count]);
    }
}

#[test]
fn home_release_uses_legacy_history_and_queued_targets_in_order() {
    use std::cell::RefCell;

    for (prior, history, unpaid, pending, expected_visits) in [
        (true, &[8, 9][..], &[9][..], false, &[][..]),
        (false, &[9, 8][..], &[9][..], false, &[("history", 9)][..]),
        (
            false,
            &[8][..],
            &[7, 9][..],
            false,
            &[("history", 8), ("unpaid", 7), ("unpaid", 9)][..],
        ),
        (false, &[8][..], &[7][..], true, &[("history", 8), ("unpaid", 7)][..]),
        (false, &[][..], &[][..], true, &[][..]),
    ] {
        let visited = RefCell::new(Vec::new());
        let observed = home_release_pending(
            prior,
            history,
            &9,
            unpaid,
            |row, target| {
                visited.borrow_mut().push(("history", *row));
                row == target
            },
            |queued, target| {
                visited.borrow_mut().push(("unpaid", *queued));
                queued == target
            },
        );
        assert_eq!(observed, pending);
        assert_eq!(&*visited.borrow(), expected_visits);
    }
}

#[test]
fn dispatched_home_history_depends_on_the_original_status() {
    use std::cell::RefCell;

    for (status, history, allowed, expected_visits) in [
        (Some("provisioning"), &[][..], true, &[][..]),
        (Some("provisioning"), &[8, 9][..], true, &[][..]),
        (Some("failed"), &[][..], false, &[][..]),
        (Some("failed"), &[8][..], false, &[8][..]),
        (Some("failed"), &[8, 9, 7][..], true, &[8, 9][..]),
        (Some("ready"), &[9][..], false, &[][..]),
        (None, &[9][..], false, &[][..]),
    ] {
        let visits = RefCell::new(Vec::new());
        let observed = dispatched_home_history_allows_release(status, history, &9, |row, target| {
            visits.borrow_mut().push(*row);
            row == target
        });
        assert_eq!(observed, allowed);
        assert_eq!(&*visits.borrow(), expected_visits);
    }
}

#[test]
fn retirement_debt_expectations_require_every_original_reference() {
    use cma_types::operation_keys::CompensationDebtKind::{ChannelUnbind, HomeStorageRelease};
    let old = RetirementDebtReference { key: "older", kind: HomeStorageRelease, origin_fence: 2 };
    let admitted = RetirementDebtReference { key: "admitted", kind: HomeStorageRelease, origin_fence: 7 };
    let wrong_fence = RetirementDebtReference { origin_fence: 6, ..admitted };
    let wrong_kind = RetirementDebtReference { kind: ChannelUnbind, ..admitted };
    fn check(references: &[RetirementDebtReference<'_>]) -> bool {
        retirement_debt_expectation_valid(RetirementDebtExpectation::Debts {
            references, kind: HomeStorageRelease, admitted_key: "admitted", admitted_fence: 7,
        })
    }
    assert!(!check(&[]));
    assert!(check(&[old]));
    assert!(check(&[old, admitted]));
    assert!(!check(&[old, admitted, old]));
    for wrong in [wrong_fence, wrong_kind] {
        assert!(!check(&[old, wrong]));
        assert!(!check(&[wrong, old]));
    }
    for (observed, valid) in [("exact", true), ("stale", false)] {
        assert_eq!(retirement_debt_expectation_valid(RetirementDebtExpectation::NoEffect {
            observed, expected: "exact",
        }), valid);
    }
}

#[test]
fn retirement_groups_stop_at_the_first_refusal() {
    use cma_types::operation_keys::CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    use std::cell::RefCell;

    for (answers, accepted, visits) in [
        ([true, true, true], true, 3),
        ([false, true, true], false, 1),
        ([true, false, true], false, 2),
        ([true, true, false], false, 3),
    ] {
        let visited = RefCell::new(Vec::new());
        let valid = retirement_debt_groups_valid(&answers[0], &answers[1], &answers[2], |group, kind| {
            visited.borrow_mut().push(kind);
            *group
        });
        assert_eq!(valid, accepted);
        assert_eq!(&*visited.borrow(), &[CredentialRevoke, ChannelUnbind, HomeStorageRelease][..visits]);
    }
}
