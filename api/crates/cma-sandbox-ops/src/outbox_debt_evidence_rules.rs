//! Decide from every stored answer together what a retirement or an owner still owes.

use cma_sandbox_domain::outbox_debt::{ExpectedDebtGroup, ExpectedDebtGroups, SettlementGate};
use cma_types::CompensationDebtKind;

use crate::outbox_debt_settlement_rules::{no_effect_proof, NoEffectClaim, NoEffectProof};
use crate::outbox_retire_plan_rules::RetirementPlanLink;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_debt_evidence_rules_spec.rs");

/// The original values from which the key of one external effect is derived.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub struct DebtEffect<'a, O> {
    pub origin: &'a O,
    pub kind: CompensationDebtKind,
    pub action: &'a str,
    pub target: &'a str,
}

// Rule — Only a recorded origin with a readable payload names an effect, with exactly its kind, action and target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_effect_rule(origin, readable, kind, action, target, result)))]
pub fn debt_effect<'a, O>(
    origin: Option<&'a O>,
    readable: bool,
    kind: CompensationDebtKind,
    action: &'a str,
    target: &'a str,
) -> Option<DebtEffect<'a, O>> {
    match origin {
        Some(origin) if readable => Some(DebtEffect {
            origin,
            kind,
            action,
            target,
        }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredOriginForm {
    Legacy,
    Recorded,
    Partial,
}

// Rule — A row without any of the three origin fields is a legacy row. A row with only some of them is damaged.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures stored_origin_form_rule(kind, id, operation, form)))]
pub fn stored_origin_form(kind: bool, id: bool, operation: bool) -> StoredOriginForm {
    if kind && id && operation {
        StoredOriginForm::Recorded
    } else if kind || id || operation {
        StoredOriginForm::Partial
    } else {
        StoredOriginForm::Legacy
    }
}

/// What the transaction found for one referenced debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebtObservation {
    Missing,
    Unresolved,
    Settled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetiringOwner<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub link: RetirementPlanLink<'a>,
}

// Rule — Every reference of the three groups is counted once and in order. Answers that do not fit the references refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_settlement_rule(expected, proofs@, retire, seen@, result)))]
pub fn retirement_settlement(
    expected: &ExpectedDebtGroups,
    proofs: &[NoEffectClaim<'_>],
    retire: RetiringOwner<'_>,
    seen: &[Vec<DebtObservation>],
) -> Option<SettlementGate> {
    if seen.len() != 3 {
        return None;
    }
    let mut missing: Vec<String> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut place: usize = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(key_texts(missing@) =~= Seq::<Seq<char>>::empty());
        assert(key_texts(unresolved@) =~= Seq::<Seq<char>>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        place <= 3,
        seen@.len() == 3,
        forall|i: int| 0 <= i < place ==> group_answers_fit(#[trigger] group_at(expected, i), seen@[i]@),
        key_texts(missing@) == gaps_until(expected, proofs@, retire, seen@, DebtObservation::Missing, place as int),
        key_texts(unresolved@) == gaps_until(expected, proofs@, retire, seen@, DebtObservation::Unresolved, place as int),
        decreases 3 - place,
    ))]
    while place < 3 {
        let (kind, group) = match place {
            0 => (CompensationDebtKind::CredentialRevoke, &expected.credential),
            1 => (CompensationDebtKind::ChannelUnbind, &expected.channel),
            _ => (CompensationDebtKind::HomeStorageRelease, &expected.home),
        };
        let answers = &seen[place];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(*group == group_at(expected, place as int) && kind == kind_at(place as int));
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost missing_before = key_texts(missing@);
            let ghost unresolved_before = key_texts(unresolved@);
        }
        match group {
            ExpectedDebtGroup::NoEffect { evidence_id } => {
                if !answers.is_empty() {
                    return None;
                }
                let claim = NoEffectClaim {
                    kind,
                    evidence: evidence_id.as_str(),
                    owner: retire.owner,
                    sandbox: retire.sandbox,
                    link: retire.link,
                };
                match no_effect_proof(proofs, claim) {
                    NoEffectProof::Proved => {}
                    NoEffectProof::Missing => missing.push(evidence_id.clone()),
                    NoEffectProof::Unresolved => unresolved.push(evidence_id.clone()),
                }
            }
            ExpectedDebtGroup::Debts { debts } => {
                if debts.is_empty() || debts.len() != answers.len() {
                    return None;
                }
                let mut index: usize = 0;
                #[cfg_attr(verus_keep_ghost, verus_spec(invariant
                    index <= debts@.len(),
                    debts@.len() == answers@.len(),
                    key_texts(missing@) == missing_before + reference_gaps(debts@, answers@, DebtObservation::Missing, index as int),
                    key_texts(unresolved@) == unresolved_before + reference_gaps(debts@, answers@, DebtObservation::Unresolved, index as int),
                    decreases debts@.len() - index,
                ))]
                while index < debts.len() {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof_decl! {
                        let ghost missing_seen = key_texts(missing@);
                        let ghost unresolved_seen = key_texts(unresolved@);
                        let ghost found = answers@[index as int];
                        let ghost key = debts@[index as int].key@;
                    }
                    match answers[index] {
                        DebtObservation::Settled => {}
                        DebtObservation::Missing => missing.push(debts[index].key.clone()),
                        DebtObservation::Unresolved => unresolved.push(debts[index].key.clone()),
                    }
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(key_texts(missing@) =~= if found is Missing { missing_seen.push(key) } else { missing_seen });
                        assert(key_texts(unresolved@) =~= if found is Unresolved { unresolved_seen.push(key) } else { unresolved_seen });
                        assert(key_texts(missing@) =~= missing_before
                            + reference_gaps(debts@, answers@, DebtObservation::Missing, index + 1));
                        assert(key_texts(unresolved@) =~= unresolved_before
                            + reference_gaps(debts@, answers@, DebtObservation::Unresolved, index + 1));
                    }
                    index += 1;
                }
            }
        }
        place += 1;
    }
    Some(SettlementGate {
        missing,
        unresolved,
    })
}

/// One debt of an owner and whether the transaction found it settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerDebt {
    pub key: String,
    pub settled: bool,
}

// Rule — An owner still owes every debt that was not found settled, in the order of the rows.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures owner_settlement_rule(rows@, gate)))]
pub fn owner_settlement(rows: &[OwnerDebt]) -> SettlementGate {
    let missing: Vec<String> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut index: usize = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(key_texts(unresolved@) =~= Seq::<Seq<char>>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows@.len(),
        missing@.len() == 0,
        key_texts(unresolved@) == owner_gaps(rows@, index as int),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if !rows[index].settled {
            unresolved.push(rows[index].key.clone());
        }
        index += 1;
    }
    SettlementGate {
        missing,
        unresolved,
    }
}
