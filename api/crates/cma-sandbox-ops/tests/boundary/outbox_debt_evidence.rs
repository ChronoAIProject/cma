use cma_sandbox_ops::outbox_debt_evidence_rules::{
    debt_effect, owner_settlement, retirement_settlement, stored_origin_form, DebtObservation,
    OwnerDebt, RetiringOwner, StoredOriginForm,
};
use cma_sandbox_ops::outbox_debt_settlement_rules::NoEffectClaim;
use cma_sandbox_ops::outbox_records::native_origin;
use cma_sandbox_ops::outbox_retire_plan_rules::RetirementPlanLink;
use cma_sandbox_ops::outbox_shared_values::{
    DebtRef, ExpectedDebtGroup, ExpectedDebtGroups, SettlementGate,
};
use cma_types::CompensationDebtKind;
use mongodb::bson::{doc, Bson};
use DebtObservation::{Missing, Settled, Unresolved};

#[test]
fn an_effect_needs_its_origin_and_a_readable_payload() {
    let kind = CompensationDebtKind::HomeStorageRelease;
    let effect = debt_effect(Some(&7), true, kind, "release", "home").unwrap();
    assert_eq!(
        (*effect.origin, effect.kind, effect.action, effect.target),
        (7, kind, "release", "home")
    );
    assert!(debt_effect(Some(&7), false, kind, "release", "home").is_none());
    assert!(debt_effect::<u64>(None, true, kind, "release", "home").is_none());
    assert!(debt_effect::<u64>(None, false, kind, "release", "home").is_none());
}

#[test]
fn some_of_the_origin_fields_are_not_a_legacy_row() {
    for fields in 0..8 {
        let (kind, id, operation) = (fields & 1 != 0, fields & 2 != 0, fields & 4 != 0);
        let expected = match fields {
            0 => StoredOriginForm::Legacy,
            7 => StoredOriginForm::Recorded,
            _ => StoredOriginForm::Partial,
        };
        assert_eq!(stored_origin_form(kind, id, operation), expected);

        let mut row = doc! {"sandbox_id": "sandbox", "owner_id": "owner", "op_fence": 7_i64};
        for (stored, field, value) in [
            (kind, "resource_kind", "sandbox"),
            (id, "resource_id", "sandbox"),
            (operation, "op_id", "operation"),
        ] {
            if stored {
                row.insert(field, value);
            }
        }
        match expected {
            StoredOriginForm::Legacy => assert!(native_origin(&row).unwrap().is_none()),
            StoredOriginForm::Partial => assert!(native_origin(&row).is_err()),
            StoredOriginForm::Recorded => {
                assert_eq!(native_origin(&row).unwrap().unwrap().op_id, "operation");
                for field in ["resource_kind", "resource_id", "op_id"] {
                    let mut null = row.clone();
                    null.insert(field, Bson::Null);
                    assert!(native_origin(&null).is_err());
                }
            }
        }
    }
    let mut null = doc! {"sandbox_id": "sandbox", "owner_id": "owner", "op_fence": 7_i64};
    null.insert("op_id", Bson::Null);
    assert!(native_origin(&null).is_err());
}

fn debts(kind: CompensationDebtKind, keys: &[&str]) -> ExpectedDebtGroup {
    ExpectedDebtGroup::Debts {
        debts: keys
            .iter()
            .map(|key| DebtRef {
                key: (*key).into(),
                kind,
                origin_fence: 7,
            })
            .collect(),
    }
}

fn no_effect(evidence: &str) -> ExpectedDebtGroup {
    ExpectedDebtGroup::NoEffect {
        evidence_id: evidence.into(),
    }
}

const RETIRING: RetiringOwner<'_> = RetiringOwner {
    owner: "owner",
    sandbox: "sandbox",
    link: RetirementPlanLink {
        operation: "retire",
        fence: 9,
    },
};

fn proof(kind: CompensationDebtKind, evidence: &'static str) -> NoEffectClaim<'static> {
    NoEffectClaim {
        kind,
        evidence,
        owner: "owner",
        sandbox: "sandbox",
        link: RETIRING.link,
    }
}

fn gate(missing: &[&str], unresolved: &[&str]) -> Option<SettlementGate> {
    let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
    Some(SettlementGate {
        missing: keys(missing),
        unresolved: keys(unresolved),
    })
}

#[test]
fn every_reference_of_a_retirement_counts_once_and_in_order() {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    let expected = ExpectedDebtGroups {
        credential: debts(CredentialRevoke, &["c1", "c2", "c3"]),
        channel: debts(ChannelUnbind, &["u1"]),
        home: debts(HomeStorageRelease, &["h1", "h2"]),
    };
    let ask = |seen: &[Vec<DebtObservation>]| retirement_settlement(&expected, &[], RETIRING, seen);
    let settled = || vec![vec![Settled; 3], vec![Settled], vec![Settled; 2]];
    assert_eq!(ask(&settled()), gate(&[], &[]));
    // The first and the last reference of each group are never lost.
    for (group, place, key) in [
        (0, 0, "c1"),
        (0, 2, "c3"),
        (1, 0, "u1"),
        (2, 0, "h1"),
        (2, 1, "h2"),
    ] {
        let mut seen = settled();
        seen[group][place] = Missing;
        assert_eq!(ask(&seen), gate(&[key], &[]));
        seen[group][place] = Unresolved;
        assert_eq!(ask(&seen), gate(&[], &[key]));
    }
    // An open debt before and after a settled one.
    assert_eq!(
        ask(&[
            vec![Unresolved, Settled, Unresolved],
            vec![Missing],
            vec![Missing, Unresolved],
        ]),
        gate(&["u1", "h1"], &["c1", "c3", "h2"])
    );
    // Answers that do not fit the references are no answer.
    for other in [
        vec![vec![Settled; 2], vec![Settled], vec![Settled; 2]],
        vec![vec![Settled; 4], vec![Settled], vec![Settled; 2]],
        vec![vec![Settled; 3], vec![], vec![Settled; 2]],
        vec![vec![Settled; 3], vec![Settled]],
        vec![vec![Settled; 3], vec![Settled], vec![Settled; 2], vec![]],
    ] {
        assert_eq!(ask(&other), None);
    }
}

#[test]
fn a_group_without_debts_needs_its_one_proof() {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    let expected = ExpectedDebtGroups {
        credential: debts(CredentialRevoke, &["c1"]),
        channel: no_effect("channel"),
        home: no_effect("home"),
    };
    let seen = [vec![Settled], vec![], vec![]];
    let ask =
        |proofs: &[NoEffectClaim<'_>]| retirement_settlement(&expected, proofs, RETIRING, &seen);
    let (channel, home) = (
        proof(ChannelUnbind, "channel"),
        proof(HomeStorageRelease, "home"),
    );
    assert_eq!(ask(&[channel, home]), gate(&[], &[]));
    assert_eq!(ask(&[home]), gate(&["channel"], &[]));
    assert_eq!(ask(&[]), gate(&["channel", "home"], &[]));
    assert_eq!(ask(&[channel, home, channel]), gate(&[], &["channel"]));
    let other = NoEffectClaim {
        owner: "other",
        ..home
    };
    assert_eq!(ask(&[channel, other]), gate(&[], &["home"]));
    // An answer for a group without references and an empty group of debts are refused.
    assert_eq!(
        retirement_settlement(
            &expected,
            &[channel, home],
            RETIRING,
            &[vec![Settled], vec![Settled], vec![]]
        ),
        None
    );
    let empty = ExpectedDebtGroups {
        credential: debts(CredentialRevoke, &[]),
        ..expected.clone()
    };
    assert_eq!(
        retirement_settlement(
            &empty,
            &[channel, home],
            RETIRING,
            &[vec![], vec![], vec![]]
        ),
        None
    );
}

#[test]
fn an_owner_owes_every_unsettled_debt_in_order() {
    let rows = |answers: &[(&str, bool)]| {
        answers
            .iter()
            .map(|(key, settled)| OwnerDebt {
                key: (*key).into(),
                settled: *settled,
            })
            .collect::<Vec<_>>()
    };
    let ask = |answers: &[(&str, bool)]| Some(owner_settlement(&rows(answers)));
    assert_eq!(ask(&[]), gate(&[], &[]));
    assert_eq!(ask(&[("a", true), ("b", true)]), gate(&[], &[]));
    assert_eq!(ask(&[("a", false), ("b", true)]), gate(&[], &["a"]));
    assert_eq!(ask(&[("a", true), ("b", false)]), gate(&[], &["b"]));
    assert_eq!(
        ask(&[("a", false), ("b", true), ("c", false)]),
        gate(&[], &["a", "c"])
    );
}
