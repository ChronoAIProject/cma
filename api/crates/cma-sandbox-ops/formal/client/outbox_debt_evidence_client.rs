use cma_sandbox_domain::outbox_debt::{DebtRef, ExpectedDebtGroup, ExpectedDebtGroups};
use cma_sandbox_ops::outbox_debt_evidence_rules::*;
use cma_sandbox_ops::outbox_debt_settlement_rules::NoEffectClaim;
use cma_types::CompensationDebtKind;
use vstd::prelude::*;

verus! {

pub fn check_debt_effect(action: &str, target: &str) {
    let origin = 7u64;
    let named = debt_effect(Some(&origin), true, CompensationDebtKind::ChannelUnbind, action, target);
    let damaged = debt_effect(Some(&origin), false, CompensationDebtKind::ChannelUnbind, action, target);
    let legacy = debt_effect::<u64>(None, true, CompensationDebtKind::ChannelUnbind, action, target);
    assert(named is Some && *named->0.origin == 7 && named->0.kind == CompensationDebtKind::ChannelUnbind && named->0.action@ == action@ && named->0.target@ == target@ && damaged is None && legacy is None); // checks debt_effect_rule with outbox_debt_evidence_client::check_debt_effect in outbox_debt_evidence::an_effect_needs_its_origin_and_a_readable_payload
}

pub fn check_stored_origin_form() {
    let legacy = stored_origin_form(false, false, false);
    let recorded = stored_origin_form(true, true, true);
    let no_operation = stored_origin_form(true, true, false);
    let only_id = stored_origin_form(false, true, false);
    let only_operation = stored_origin_form(false, false, true);
    assert(legacy == StoredOriginForm::Legacy && recorded == StoredOriginForm::Recorded && no_operation == StoredOriginForm::Partial && only_id == StoredOriginForm::Partial && only_operation == StoredOriginForm::Partial); // checks stored_origin_form_rule with outbox_debt_evidence_client::check_stored_origin_form in outbox_debt_evidence::some_of_the_origin_fields_are_not_a_legacy_row
}

proof fn two_answers(debts: Seq<DebtRef>, answers: Seq<DebtObservation>, wanted: DebtObservation)
    ensures
        reference_gaps(debts, answers, wanted, 2) == ({
            let first = if answers[0] == wanted { seq![debts[0].key@] } else { Seq::empty() };
            if answers[1] == wanted { first.push(debts[1].key@) } else { first }
        }),
{
    reveal_with_fuel(reference_gaps, 3);
    assert(Seq::<Seq<char>>::empty().push(debts[0].key@) =~= seq![debts[0].key@]);
}

// The first credential is unresolved, the second is missing, the channel has no proof and the Home is settled.
pub fn check_retirement_settlement(first: String, second: String, evidence: String, home: String, retire: RetiringOwner<'_>) {
    let credential = vec![
        DebtRef { key: first, kind: CompensationDebtKind::CredentialRevoke, origin_fence: 7 },
        DebtRef { key: second, kind: CompensationDebtKind::CredentialRevoke, origin_fence: 8 },
    ];
    let homes = vec![DebtRef { key: home, kind: CompensationDebtKind::HomeStorageRelease, origin_fence: 7 }];
    let ghost (one, two, none) = (first@, second@, evidence@);
    let expected = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts { debts: credential },
        channel: ExpectedDebtGroup::NoEffect { evidence_id: evidence },
        home: ExpectedDebtGroup::Debts { debts: homes },
    };
    let proofs: [NoEffectClaim<'_>; 0] = [];
    let seen = [
        vec![DebtObservation::Unresolved, DebtObservation::Missing],
        Vec::new(),
        vec![DebtObservation::Settled],
    ];
    let gate = retirement_settlement(&expected, &proofs, retire, &seen);
    let short = [vec![DebtObservation::Settled], Vec::new(), vec![DebtObservation::Settled]];
    let lost = retirement_settlement(&expected, &proofs, retire, &short);
    proof {
        reveal_with_fuel(gaps_until, 4);
        reveal_with_fuel(reference_gaps, 2);
        two_answers(credential@, seen@[0]@, DebtObservation::Missing);
        two_answers(credential@, seen@[0]@, DebtObservation::Unresolved);
        assert(group_answers_fit(group_at(&expected, 0), seen@[0]@));
        assert(group_answers_fit(group_at(&expected, 1), seen@[1]@));
        assert(group_answers_fit(group_at(&expected, 2), seen@[2]@));
        assert(!group_answers_fit(group_at(&expected, 0), short@[0]@));
        assert(gaps_until(&expected, proofs@, retire, seen@, DebtObservation::Missing, 3) =~= seq![two, none]);
        assert(gaps_until(&expected, proofs@, retire, seen@, DebtObservation::Unresolved, 3) =~= seq![one]);
    }
    assert(gate is Some && key_texts(gate->0.missing@) == seq![two, none] && key_texts(gate->0.unresolved@) == seq![one] && lost is None); // checks retirement_settlement_rule with outbox_debt_evidence_client::check_retirement_settlement in outbox_debt_evidence::every_reference_of_a_retirement_counts_once_and_in_order
}

pub fn check_owner_settlement(first: String, second: String) {
    let ghost one = first@;
    let rows = [OwnerDebt { key: first, settled: false }, OwnerDebt { key: second, settled: true }];
    let gate = owner_settlement(&rows);
    proof {
        reveal_with_fuel(owner_gaps, 3);
        assert(owner_gaps(rows@, 2) =~= seq![one]);
    }
    assert(gate.missing@.len() == 0 && key_texts(gate.unresolved@) == seq![one]); // checks owner_settlement_rule with outbox_debt_evidence_client::check_owner_settlement in outbox_debt_evidence::an_owner_owes_every_unsettled_debt_in_order
}

}
