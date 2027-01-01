//! Read in the caller's transaction whether a stored cleanup debt is settled by its own proof.

use bson::{Bson, Document};
use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_debt_transaction::DebtSession;
use cma_types::{CompensationDebtKind, SubjectId};

use super::credential_expiry;
use super::fields::{decode, integer, optional_document, status, string};
use super::home_state::{
    valid_home_group_finality, validate_reservation_finality, HomeReleaseFinality,
    HomeReservationFinality,
};
use super::identity::{digest, nonempty, DebtOriginStorageExt as _};
use super::row_state::{
    decode_payload, guard_resolution, linked_guard_matches, source_guard, validate_state,
};
use super::stored_identity::{verify_stored_identity, RowChecks};
use super::{fence, kind, native_origin, origin_identity, prepared, DebtPayload};
use crate::outbox_debt_evidence_rules::{
    owner_settlement, retirement_settlement, DebtObservation, OwnerDebt, RetiringOwner,
};
use crate::outbox_debt_settlement_rules::{
    debt_is_settled, debt_reference_fence, debt_successor, external_settlement, same_debt_kind,
    undispatched_guard_settles, DebtDestination, ExternalEvidence, HomeFinality, NoEffectClaim,
};
use crate::outbox_payable_mint_rules::{
    payable_reference_origin, payable_scope_field, ReferenceOrigin, ReferenceResource,
};
use crate::outbox_retire_plan_rules::{ObservedMintGuard, RetirementPlanLink};
use crate::outbox_row_state_rules::debt_has_payable_targets;
use crate::outbox_shared_values::{
    DebtRef, DebtResource, ExpectedDebtGroup, ExpectedDebtGroups, Origin, RetirementNoEffectProof,
    SettlementGate,
};

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;

// formal: no decision — Borrow the stored payload document.
fn read_payload(row: &Document) -> Result<&Document, WriterError> {
    row.get_document("payload")
        .map_err(|_| WriterError::Invalid("stored debt payload"))
}

// formal: blocked — Decode the stored settlement and compare its finality with its evidence through outbox_debt_settlement_rules::external_settlement. | BSON boundary | The stored document is outside the proof. | outbox_settlement_proof::a_debt_is_settled_only_with_its_own_proof
fn external_settlement_is_valid(row: &Document, checks: RowChecks) -> Result<bool, WriterError> {
    if !debt_is_settled(status(row)?) {
        return Ok(false);
    }
    let Some(settlement) = optional_document(row, "settlement")? else {
        return Ok(false);
    };
    integer(settlement, "at_ms")?;
    let evidence_id = string(settlement, "evidence_id")?;
    if evidence_id.starts_with(credential_expiry::EVIDENCE_PREFIX)
        || settlement.contains_key(credential_expiry::RECEIPT)
    {
        return credential_expiry::valid_receipt(row, settlement, checks);
    }
    let payload = decode_payload(row, kind(row)?, native_origin(row)?.as_ref());
    match payload {
        Ok(DebtPayload::HomeReservation(reservation)) => {
            let finality = optional_document(settlement, "reservation_finality")?
                .map(decode::<HomeReservationFinality>)
                .transpose()?;
            let finality = finality.as_ref().map(|finality| HomeFinality {
                evidence: &finality.evidence_id,
                valid: validate_reservation_finality(&reservation, finality).is_ok(),
            });
            Ok(external_settlement(
                evidence_id,
                ExternalEvidence::Home(finality),
            ))
        }
        Ok(DebtPayload::HomeGroup(targets)) => {
            let proof = stored_group_finality(settlement);
            let finality = proof.as_deref().and_then(|proof| {
                let key = row.get_str("debt_key").ok()?;
                Some(HomeFinality {
                    evidence: &proof.first()?.evidence_id,
                    valid: valid_home_group_finality(key, &targets, proof),
                })
            });
            Ok(external_settlement(
                evidence_id,
                ExternalEvidence::Home(finality),
            ))
        }
        Ok(DebtPayload::MigratedCredential {
            unobserved: true, ..
        })
        | Err(_) => Ok(external_settlement(
            evidence_id,
            ExternalEvidence::Unpayable,
        )),
        Ok(_) => Ok(external_settlement(
            evidence_id,
            ExternalEvidence::Other {
                reservation: settlement.contains_key("reservation_finality"),
                group: settlement.contains_key("home_group_finality"),
            },
        )),
    }
}

// formal: no decision — Decode the stored group finality. An unreadable list counts as none.
fn stored_group_finality(settlement: &Document) -> Option<Vec<HomeReleaseFinality>> {
    let proof = settlement.get_array("home_group_finality").ok()?.clone();
    bson::deserialize_from_bson(Bson::Array(proof)).ok()
}

// formal: no decision — Borrow an operation and its fence as one link.
pub fn plan_link(operation: &str, fence: u64) -> RetirementPlanLink<'_> {
    RetirementPlanLink { operation, fence }
}

// formal: no decision — Borrow a stored retirement link.
pub fn recorded_link(link: &RetireLink) -> RetirementPlanLink<'_> {
    plan_link(&link.op_id, link.fence)
}

// formal: no decision — Borrow the resource of an origin and the retirement link it stands for.
fn debt_destination(origin: &Origin) -> DebtDestination<'_> {
    DebtDestination {
        identity: origin_identity(origin),
        link: plan_link(&origin.op_id, origin.op_fence),
    }
}

// formal: no decision — Borrow the stored resolution in the form of the transfer rule.
pub fn observed_guard(resolution: Option<&GuardResolution>) -> ObservedMintGuard<'_> {
    match resolution {
        None => ObservedMintGuard::Unresolved,
        Some(GuardResolution::DispatchNeverReserved { retirement }) => {
            ObservedMintGuard::NeverReserved(retirement.as_ref().map(recorded_link))
        }
        Some(GuardResolution::RollbackActivated) => ObservedMintGuard::RollbackActivated,
        Some(GuardResolution::GuardClearedOnSuccess) => ObservedMintGuard::ClearedOnSuccess,
        Some(GuardResolution::TransferredTo { .. }) => ObservedMintGuard::Transferred,
    }
}

/// The canonical phase and receipt validator for one referenced debt row.
// formal: blocked — Validate the row, its source guard and then its resolution on the same session through debt_is_settled, undispatched_guard_settles and external_settlement. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::a_guard_is_settled_by_its_own_end
pub async fn reference_settled(
    debts: &mut DebtSession<'_>,
    row: &Document,
    retirement: Option<&Origin>,
    checks: RowChecks,
) -> Result<bool, WriterError> {
    verify_stored_identity(row, checks)?;
    if !debt_is_settled(status(row)?) {
        return Ok(false);
    }
    let origin = native_origin(row)?;
    if validate_state(row, kind(row)?, origin.as_ref()).is_err() {
        return Ok(false);
    }
    if let Some(source_key) = source_guard(row)? {
        let Some(source) = debts.read(source_key).await? else {
            return Ok(false);
        };
        if !linked_guard_matches(&source, row, |row| verify_stored_identity(row, checks))
            .unwrap_or(false)
        {
            return Ok(false);
        }
    }
    match guard_resolution(row)? {
        Some(GuardResolution::GuardClearedOnSuccess) => {
            let Some(successor) = optional_document(row, "retirement_successor")? else {
                return Ok(false);
            };
            let link = successor
                .get_document("retirement")
                .map_err(|_| WriterError::Invalid("retirement successor authority"))?;
            transferred_settlement(
                debts,
                row,
                retirement,
                &decode(link)?,
                string(successor, "key")?,
                checks,
            )
            .await
        }
        Some(GuardResolution::DispatchNeverReserved { retirement: link }) => {
            let payload = read_payload(row)?;
            if link
                .as_ref()
                .is_some_and(|link| nonempty(&link.op_id).is_err())
            {
                return Ok(false);
            }
            let mint_guard = origin
                .as_ref()
                .is_some_and(|origin| origin.mint_guard_key(payload).is_some());
            Ok(undispatched_guard_settles(
                kind(row)?,
                mint_guard,
                prepared(row)?.is_some(),
                link.as_ref().map(recorded_link),
                fence(row)?,
                retirement.map(|retire| plan_link(&retire.op_id, retire.op_fence)),
            ))
        }
        Some(GuardResolution::TransferredTo {
            retirement: link,
            successor_key,
        }) => transferred_settlement(debts, row, retirement, &link, &successor_key, checks).await,
        Some(GuardResolution::RollbackActivated) | None => external_settlement_is_valid(row, checks),
    }
}

// formal: blocked — Read the successor on the same session and require the recorded retirement through outbox_debt_settlement_rules::debt_successor. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::a_handed_over_guard_is_settled_by_its_successor
async fn transferred_settlement(
    debts: &mut DebtSession<'_>,
    source: &Document,
    retirement: Option<&Origin>,
    link: &RetireLink,
    successor_key: &str,
    checks: RowChecks,
) -> Result<bool, WriterError> {
    let Some(successor) = debts.read(successor_key).await? else {
        return Ok(false);
    };
    let Some(destination) = native_origin(&successor)? else {
        return Ok(false);
    };
    if !debt_successor(
        recorded_link(link),
        debt_destination(&destination),
        retirement.map(debt_destination),
    ) {
        return Ok(false);
    }
    if !linked_guard_matches(source, &successor, |row| {
        verify_stored_identity(row, checks)
    })
    .unwrap_or(false)
    {
        return Ok(false);
    }
    external_settlement_is_valid(&successor, checks)
}

// formal: blocked — Compare the sealed groups and look up each reference in order on the same session. outbox_debt_evidence_rules::retirement_settlement reduces all answers. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::a_retirement_counts_every_sealed_reference
pub async fn check_retirement_groups(
    debts: &mut DebtSession<'_>,
    retire: &Origin,
    parent: &Document,
    expected: &ExpectedDebtGroups,
    checks: RowChecks,
) -> Result<SettlementGate, WriterError> {
    let sealed = optional_document(parent, "retirement_expected_debt_groups")?
        .ok_or(WriterError::Invalid(
            "missing sealed retirement debt groups",
        ))
        .and_then(decode::<ExpectedDebtGroups>)?;
    if &sealed != expected {
        return Err(WriterError::DuplicateConflict);
    }
    let groups = [
        (CREDENTIAL, &expected.credential),
        (CompensationDebtKind::ChannelUnbind, &expected.channel),
        (CompensationDebtKind::HomeStorageRelease, &expected.home),
    ];
    let proofs = match parent.get("retirement_no_effect_proofs") {
        None => Vec::new(),
        Some(value) => bson::deserialize_from_bson::<Vec<RetirementNoEffectProof>>(value.clone())
            .map_err(|_| WriterError::Invalid("retirement no-effect proofs"))?,
    };
    let claims = proofs.iter().map(no_effect_claim).collect::<Vec<_>>();
    let mut seen: [Vec<DebtObservation>; 3] = Default::default();
    for ((kind_expected, group), answers) in groups.into_iter().zip(&mut seen) {
        let references = match group {
            ExpectedDebtGroup::NoEffect { evidence_id } => {
                nonempty(evidence_id)?;
                continue;
            }
            ExpectedDebtGroup::Debts { debts: named } if debt_has_payable_targets(named.len()) => {
                named
            }
            ExpectedDebtGroup::Debts { .. } => {
                return Err(WriterError::Invalid("empty retirement group"))
            }
        };
        for reference in references {
            if !same_debt_kind(reference.kind, kind_expected) {
                return Err(WriterError::Invalid("retirement debt reference"));
            }
            if !digest(&reference.key) {
                return Err(WriterError::Invalid("retirement debt reference"));
            }
            let Some(row) = debts.read(&reference.key).await? else {
                answers.push(DebtObservation::Missing);
                continue;
            };
            let settled =
                retirement_reference_settled(debts, &row, retire, reference, checks).await?;
            answers.push(if settled {
                DebtObservation::Settled
            } else {
                DebtObservation::Unresolved
            });
        }
    }
    let retiring = RetiringOwner {
        owner: retire.owner_id.as_str(),
        sandbox: retire.sandbox_id.as_str(),
        link: plan_link(&retire.op_id, retire.op_fence),
    };
    retirement_settlement(expected, &claims, retiring, &seen)
        .ok_or(WriterError::Invalid("incomplete retirement settlement"))
}

// formal: blocked — Read the fields of the referenced row in their order and refuse at the first one of another owner, Sandbox, fence or kind. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::a_retirement_counts_every_sealed_reference
async fn retirement_reference_settled(
    debts: &mut DebtSession<'_>,
    row: &Document,
    retire: &Origin,
    reference: &DebtRef,
    checks: RowChecks,
) -> Result<bool, WriterError> {
    if !payable_scope_field(string(row, "owner_id")?, retire.owner_id.as_str()) {
        return Ok(false);
    }
    if !payable_scope_field(string(row, "sandbox_id")?, retire.sandbox_id.as_str()) {
        return Ok(false);
    }
    if !debt_reference_fence(fence(row)?, reference.origin_fence) {
        return Ok(false);
    }
    if !same_debt_kind(kind(row)?, reference.kind) {
        return Ok(false);
    }
    if !reference_matches_retirement(row, retire)? {
        return Ok(false);
    }
    reference_settled(debts, row, Some(retire), checks).await
}

// formal: blocked — Look up every debt of the owner on the same session. outbox_debt_evidence_rules::owner_settlement reduces all answers. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::an_owner_gate_reads_every_debt_in_one_session
pub async fn check_owner(
    debts: &mut DebtSession<'_>,
    owner: &SubjectId,
    checks: RowChecks,
) -> Result<SettlementGate, WriterError> {
    nonempty(owner.as_str())?;
    let mut answers = Vec::new();
    let mut rows = debts.owner_debts(owner.as_str()).await?;
    while let Some(row) = rows.next(debts).await? {
        let settled = reference_settled(debts, &row, None, checks).await?;
        answers.push(OwnerDebt {
            key: string(&row, "_id")?.to_owned(),
            settled,
        });
    }
    Ok(owner_settlement(&answers))
}

// formal: no decision — Borrow every field of one stored proof that a group had no effect.
fn no_effect_claim(proof: &RetirementNoEffectProof) -> NoEffectClaim<'_> {
    NoEffectClaim {
        kind: proof.kind,
        evidence: &proof.evidence_id,
        owner: proof.owner_id.as_str(),
        sandbox: proof.sandbox_id.as_str(),
        link: plan_link(&proof.op_id, proof.origin_fence),
    }
}

// formal: no decision — Decode the native origin and use the shared typed retirement comparison.
pub fn reference_matches_retirement(row: &Document, retire: &Origin) -> Result<bool, WriterError> {
    let origin = native_origin(row)?;
    Ok(payable_reference_origin(
        origin.as_ref().map(reference_origin),
        reference_origin(retire),
    ))
}

// formal: no decision — Project the resource tag, exact identifier and admission fence.
fn reference_origin(origin: &Origin) -> ReferenceOrigin<'_> {
    ReferenceOrigin {
        resource: reference_resource(&origin.resource),
        op_id: &origin.op_id,
        op_fence: origin.op_fence,
    }
}

// formal: no decision — Project the original typed resource and exact identifier.
pub fn reference_resource(resource: &DebtResource) -> ReferenceResource<'_> {
    match resource {
        DebtResource::Sandbox(id) => ReferenceResource::Sandbox(id.as_str()),
        DebtResource::Workspace(id) => ReferenceResource::Workspace(id.as_str()),
        DebtResource::Agent(id) => ReferenceResource::Agent(id.as_str()),
    }
}
