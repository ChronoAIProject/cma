verus! {

pub open spec fn debt_effect_rule<'a, O>(
    origin: Option<&'a O>, readable: bool, kind: CompensationDebtKind, action: &'a str, target: &'a str,
    result: Option<DebtEffect<'a, O>>,
) -> bool {
    match result {
        Some(effect) => readable && origin == Some(effect.origin) && effect.kind == kind
            && effect.action@ == action@ && effect.target@ == target@,
        None => !readable || origin is None,
    }
}

pub open spec fn stored_origin_form_rule(kind: bool, id: bool, operation: bool, form: StoredOriginForm) -> bool {
    match form {
        StoredOriginForm::Legacy => !kind && !id && !operation,
        StoredOriginForm::Recorded => kind && id && operation,
        StoredOriginForm::Partial => (kind || id || operation) && !(kind && id && operation),
    }
}

pub open spec fn key_texts(keys: Seq<String>) -> Seq<Seq<char>> {
    keys.map_values(|key: String| key@)
}

pub open spec fn kind_at(place: int) -> CompensationDebtKind {
    if place == 0 { CompensationDebtKind::CredentialRevoke }
    else if place == 1 { CompensationDebtKind::ChannelUnbind }
    else { CompensationDebtKind::HomeStorageRelease }
}

pub open spec fn group_at(expected: &ExpectedDebtGroups, place: int) -> ExpectedDebtGroup {
    if place == 0 { expected.credential } else if place == 1 { expected.channel } else { expected.home }
}

// A group of debts has one answer for each reference. A group without debts has none.
pub open spec fn group_answers_fit(group: ExpectedDebtGroup, answers: Seq<DebtObservation>) -> bool {
    match group {
        ExpectedDebtGroup::Debts { debts } => debts@.len() > 0 && answers.len() == debts@.len(),
        ExpectedDebtGroup::NoEffect { .. } => answers.len() == 0,
    }
}

// The keys of the first `count` references that were answered with `wanted`, in their order.
pub open spec fn reference_gaps(
    debts: Seq<cma_sandbox_domain::outbox_debt::DebtRef>, answers: Seq<DebtObservation>, wanted: DebtObservation, count: int,
) -> Seq<Seq<char>>
    decreases count,
{
    if count <= 0 {
        Seq::empty()
    } else {
        let before = reference_gaps(debts, answers, wanted, count - 1);
        if answers[count - 1] == wanted { before.push(debts[count - 1].key@) } else { before }
    }
}

// What the stored proofs say about a group without debts.
pub open spec fn no_effect_answer(
    proofs: Seq<NoEffectClaim<'_>>, kind: CompensationDebtKind, evidence: Seq<char>, retire: RetiringOwner<'_>,
) -> DebtObservation {
    if forall|i: int| 0 <= i < proofs.len() ==> (#[trigger] proofs[i]).kind != kind {
        DebtObservation::Missing
    } else if exists|at: int| #[trigger] crate::outbox_debt_settlement_rules::only_claim_of_kind(proofs, kind, at)
        && proofs[at].evidence@ == evidence && proofs[at].owner@ == retire.owner@ && proofs[at].sandbox@ == retire.sandbox@
        && proofs[at].link.operation@ == retire.link.operation@ && proofs[at].link.fence == retire.link.fence {
        DebtObservation::Settled
    } else {
        DebtObservation::Unresolved
    }
}

pub open spec fn group_gaps(
    group: ExpectedDebtGroup, kind: CompensationDebtKind, proofs: Seq<NoEffectClaim<'_>>, retire: RetiringOwner<'_>,
    answers: Seq<DebtObservation>, wanted: DebtObservation,
) -> Seq<Seq<char>> {
    match group {
        ExpectedDebtGroup::Debts { debts } => reference_gaps(debts@, answers, wanted, debts@.len() as int),
        ExpectedDebtGroup::NoEffect { evidence_id } => if no_effect_answer(proofs, kind, evidence_id@, retire) == wanted {
            seq![evidence_id@]
        } else {
            Seq::empty()
        },
    }
}

// The gaps of the first `count` groups, credentials before channels before Homes.
pub open spec fn gaps_until(
    expected: &ExpectedDebtGroups, proofs: Seq<NoEffectClaim<'_>>, retire: RetiringOwner<'_>,
    seen: Seq<Vec<DebtObservation>>, wanted: DebtObservation, count: int,
) -> Seq<Seq<char>>
    decreases count,
{
    if count <= 0 {
        Seq::empty()
    } else {
        gaps_until(expected, proofs, retire, seen, wanted, count - 1)
            + group_gaps(group_at(expected, count - 1), kind_at(count - 1), proofs, retire, seen[count - 1]@, wanted)
    }
}

pub open spec fn retirement_settlement_rule(
    expected: &ExpectedDebtGroups, proofs: Seq<NoEffectClaim<'_>>, retire: RetiringOwner<'_>,
    seen: Seq<Vec<DebtObservation>>, result: Option<SettlementGate>,
) -> bool {
    let fits = seen.len() == 3
        && forall|i: int| 0 <= i < 3 ==> group_answers_fit(#[trigger] group_at(expected, i), seen[i]@);
    match result {
        None => !fits,
        Some(gate) => fits
            && key_texts(gate.missing@) == gaps_until(expected, proofs, retire, seen, DebtObservation::Missing, 3)
            && key_texts(gate.unresolved@) == gaps_until(expected, proofs, retire, seen, DebtObservation::Unresolved, 3),
    }
}

pub open spec fn owner_gaps(rows: Seq<OwnerDebt>, count: int) -> Seq<Seq<char>>
    decreases count,
{
    if count <= 0 {
        Seq::empty()
    } else {
        let before = owner_gaps(rows, count - 1);
        if rows[count - 1].settled { before } else { before.push(rows[count - 1].key@) }
    }
}

pub open spec fn owner_settlement_rule(rows: Seq<OwnerDebt>, gate: SettlementGate) -> bool {
    gate.missing@.len() == 0 && key_texts(gate.unresolved@) == owner_gaps(rows, rows.len() as int)
}

}
