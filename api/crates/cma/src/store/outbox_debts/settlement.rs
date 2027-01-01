use super::retire_plan::{mint_projection, origin_identity};
use super::row_state::{
    guard_resolution, linked_guard_matches, retirement_link_from_origin, source_guard,
    validate_state,
};
pub(super) use super::stored_identity::verify_stored_identity;
use super::worker::kind;
use super::writer::reference_matches_retirement;
use super::*;
use cma_core_store::outbox_debt_transaction as debt_rows;
use cma_sandbox_ops::outbox_custody_rules::custody_write_matched;
use cma_sandbox_ops::outbox_debt_settlement_rules::{
    debt_is_settled, debt_reference_fence, debt_successor, external_settlement, no_effect_proof,
    preemption_names, reservations_complete, reserved_debt, same_debt_kind,
    undispatched_guard_settles, DebtDestination, ExternalEvidence, HomeFinality, NoEffectClaim,
    NoEffectProof, ReservedDebt,
};
use cma_sandbox_ops::outbox_debt_write_rules::{
    guard_handover, preemption_proof, GuardHandover, PreemptionProof,
};
use cma_sandbox_ops::outbox_payable_mint_rules::payable_scope_field;
use cma_sandbox_ops::outbox_retire_plan_rules::{
    mint_guard_transfer_route, retirement_successor_write, retirement_target_route,
    MintGuardTransferRoute, ObservedMintGuard, RetirementPlanLink, RetirementSuccessorWrite,
    RetirementTargetRoute,
};
use cma_sandbox_ops::outbox_row_state_rules::{debt_has_payable_targets, row_link_identity};
use cma_sandbox_ops::outbox_settlement_rules::retirement_reservation_fence;

#[path = "settlement/payable_mint_port.rs"]
mod payable_mint;

// formal: no decision — Borrow the stored payload document.
fn read_payload(row: &Document) -> Result<&Document, WriterError> {
    row.get_document("payload")
        .map_err(|_| WriterError::Invalid("stored debt payload"))
}

// formal: core — Decode the stored settlement and compare its finality with its evidence. | cma_sandbox_ops::outbox_debt_settlement_rules::external_settlement
fn external_settlement_is_valid(row: &Document) -> Result<bool, WriterError> {
    if !debt_is_settled(status(row)?) {
        return Ok(false);
    }
    let Some(settlement) = optional_document(row, "settlement")? else {
        return Ok(false);
    };
    integer(settlement, "at_ms")?;
    let evidence_id = string(settlement, "evidence_id")?;
    let payload = super::row_state::decode_payload(row, kind(row)?, native_origin(row)?.as_ref());
    match payload {
        Ok(DebtPayload::HomeReservation(reservation)) => {
            let finality = optional_document(settlement, "reservation_finality")?
                .map(decode::<HomeReservationFinality>)
                .transpose()?;
            let finality = finality.as_ref().map(|finality| HomeFinality {
                evidence: &finality.evidence_id,
                valid: super::row_state::validate_reservation_finality(&reservation, finality)
                    .is_ok(),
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
                    valid: super::worker::valid_home_group_finality(key, &targets, proof),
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
    mongodb::bson::deserialize_from_bson(Bson::Array(proof)).ok()
}

// formal: blocked — Decode and validate the recorded mint request. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_guard_activation_and_clear_are_fenced
pub(super) fn prepared(row: &Document) -> Result<Option<PreparedMintIdentity>, WriterError> {
    let prepared = optional_document(row, "prepared")?
        .map(decode)
        .transpose()?;
    if let Some(identity) = &prepared {
        PreparedMintIdentity::validate(identity)?;
    }
    Ok(prepared)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetirementPreemption {
    predecessor_op_id: String,
    predecessor_write_fence: u64,
    retire_op_id: String,
    retire_fence: u64,
    reserved_debts: Vec<DebtRef>,
}

impl OutboxDebtStore {
    // formal: blocked — Read every reserved debt on the same session through preemption_proof, preemption_names, retirement_reservation_fence, reserved_debt and reservations_complete. | MongoDB driver | The driver call and its session are outside the proof. | store::outbox_debts::review_mongo_tests::d1_outbox_preemption_requires_proof_of_every_skipped_fence
    async fn verify_guard_preemption(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        retire: &Origin,
        parent: &Document,
    ) -> Result<(), WriterError> {
        let evidence = optional_document(parent, "retirement_preemption")?;
        let predecessor = plan_link(&guard.origin.op_id, guard.origin.write_fence);
        let winner = plan_link(&retire.op_id, retire.op_fence);
        match preemption_proof(evidence.is_some(), predecessor.fence, winner.fence) {
            PreemptionProof::Direct => return Ok(()),
            PreemptionProof::Superseded => return Err(WriterError::Superseded),
            PreemptionProof::Stored => {}
        }
        let proof: RetirementPreemption = decode(evidence.ok_or(WriterError::Superseded)?)?;
        if !preemption_names(
            plan_link(&proof.predecessor_op_id, proof.predecessor_write_fence),
            predecessor,
            plan_link(&proof.retire_op_id, proof.retire_fence),
            winner,
        ) {
            return Err(WriterError::Superseded);
        }
        let first = guard.origin.write_fence + 1;
        let mut reserved = std::collections::BTreeSet::new();
        for reference in proof.reserved_debts {
            if !retirement_reservation_fence(first, retire.op_fence, reference.origin_fence) {
                return Err(WriterError::Invalid("retirement reservation fence"));
            }
            let row = self
                .read(tx, &reference.key)
                .await?
                .ok_or(WriterError::Missing)?;
            verify_stored_identity(&row)?;
            let stored = ReservedDebt {
                kind: kind(&row)?,
                fence: fence(&row)?,
                sandbox: string(&row, "sandbox_id")?,
                owner: string(&row, "owner_id")?,
            };
            let expected = ReservedDebt {
                kind: reference.kind,
                fence: reference.origin_fence,
                sandbox: retire.sandbox_id.as_str(),
                owner: retire.owner_id.as_str(),
            };
            if !reserved_debt(native_origin(&row)?.is_some(), stored, expected) {
                return Err(WriterError::Invalid("retirement reservation identity"));
            }
            reserved.insert(reference.origin_fence);
        }
        if !reservations_complete(reserved.len(), first, retire.op_fence) {
            return Err(WriterError::Invalid(
                "incomplete retirement reservation proof",
            ));
        }
        Ok(())
    }

    // formal: core — Follow the one route of the stored guard. The successor debt is stored before the guard resolves. | cma_sandbox_ops::outbox_retire_plan_rules::mint_guard_transfer_route
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn transfer(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        retire: &Origin,
        parent: &Document,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal_credential: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<RetireCredentialGroup, WriterError> {
        let row = match context.guard_row {
            Some(row) => {
                Self::validate_guard_row(guard, row)?;
                std::borrow::Cow::Borrowed(row)
            }
            None => std::borrow::Cow::Owned(self.read_guard(tx, guard).await?),
        };
        let original = guard.origin.reference(CREDENTIAL);
        let successor = retire.reference(CREDENTIAL);
        let link = retirement_link_from_origin(retire);
        let mint = prepared(&row)?.map(|identity| identity.target(guard.mint_key.as_str()));
        let stat = status(&row)?;
        let resolution = guard_resolution(&row)?;
        let mut extra = Vec::new();
        for target in targets {
            let guarded = mint.as_ref().and_then(mint_projection);
            match retirement_target_route(guard.mint_key.as_str(), guarded, mint_projection(target))
            {
                RetirementTargetRoute::Preserve => extra.push(target.clone()),
                RetirementTargetRoute::AlreadyGuarded => {}
                RetirementTargetRoute::Conflict => return Err(WriterError::DuplicateConflict),
            }
        }
        let mut debts = vec![original];
        let mut source_guard = None;
        let mut resolve = None;
        let winner = plan_link(&link.op_id, link.fence);
        let observed = observed_guard(resolution.as_ref());
        match mint_guard_transfer_route(stat, observed, mint.is_some(), winner) {
            MintGuardTransferRoute::Fresh => {
                self.verify_guard_preemption(tx, guard, retire, parent)
                    .await?;
                resolve = Some(match guard_handover(mint) {
                    GuardHandover::Transfer(mint) => {
                        extra.push(mint);
                        source_guard = Some(guard.debt_key.as_str());
                        GuardResolution::TransferredTo {
                            retirement: link,
                            successor_key: successor.key.clone(),
                        }
                    }
                    GuardHandover::NeverDispatched => GuardResolution::DispatchNeverReserved {
                        retirement: Some(link),
                    },
                });
            }
            MintGuardTransferRoute::Preserve => {}
            MintGuardTransferRoute::WriteSuccessor => {
                extra.push(mint.ok_or(WriterError::Invalid("successful mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
                self.link_successful_guard(tx, guard, &row, &link, &successor.key)
                    .await?;
            }
            MintGuardTransferRoute::MissingSuccessfulMint => {
                return Err(WriterError::Invalid("successful mint identity"));
            }
            // The bulk plan leaves a guard that was already handed over to this path.
            MintGuardTransferRoute::FallBack => {
                let (key, recorded) = recorded_transfer(resolution.as_ref());
                if !row_link_identity(key, recorded, &successor.key, winner) {
                    return Err(WriterError::Superseded);
                }
                extra.push(mint.ok_or(WriterError::Invalid("transferred mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
            }
            MintGuardTransferRoute::Superseded => return Err(WriterError::Superseded),
        }
        if debt_has_payable_targets(extra.len()) {
            self.put_transfer_credential(
                tx,
                retire,
                extra,
                source_guard,
                now_ms,
                context.known_debt_ids,
                seal_credential,
            )
            .await?;
            debts.push(successor);
        }
        if let Some(resolution) = resolve {
            self.resolve_guard(tx, guard, &row, resolution, None)
                .await?;
        }
        Ok(RetireCredentialGroup { debts })
    }

    // formal: core — Record the successor once. Another recorded successor refuses. | cma_sandbox_ops::outbox_retire_plan_rules::retirement_successor_write
    async fn link_successful_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        retirement: &RetireLink,
        key: &str,
    ) -> Result<(), WriterError> {
        let successor = doc! {"retirement": encode(retirement)?, "key": key};
        let recorded = optional_document(row, "retirement_successor")?;
        match retirement_successor_write(recorded.map(|stored| *stored == successor)) {
            RetirementSuccessorWrite::Keep => return Ok(()),
            RetirementSuccessorWrite::Conflict => return Err(WriterError::DuplicateConflict),
            RetirementSuccessorWrite::Write => {}
        }
        let cleared = encode(&GuardResolution::GuardClearedOnSuccess)?;
        let filter = debt_rows::unlinked_guard_filter(guard.envelope()?, cleared);
        let update = debt_rows::guard_successor_update(successor);
        let matched = debt_rows::write_debt(&self.rows, filter, update, tx).await?;
        if !custody_write_matched(matched) {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}

// formal: no decision — Borrow an operation and its fence as one link.
fn plan_link(operation: &str, fence: u64) -> RetirementPlanLink<'_> {
    RetirementPlanLink { operation, fence }
}

// formal: no decision — Borrow a stored retirement link.
fn recorded_link(link: &RetireLink) -> RetirementPlanLink<'_> {
    plan_link(&link.op_id, link.fence)
}

// formal: no decision — Borrow the resource of an origin and the retirement link it stands for.
fn debt_destination(origin: &Origin) -> DebtDestination<'_> {
    DebtDestination {
        identity: origin_identity(origin),
        link: plan_link(&origin.op_id, origin.op_fence),
    }
}

// formal: no decision — Borrow the successor key and the retirement that a handed-over guard recorded.
fn recorded_transfer(
    resolution: Option<&GuardResolution>,
) -> (Option<&str>, Option<RetirementPlanLink<'_>>) {
    match resolution {
        Some(GuardResolution::TransferredTo {
            retirement,
            successor_key,
        }) => (Some(successor_key), Some(recorded_link(retirement))),
        _ => (None, None),
    }
}

// formal: no decision — Borrow the stored resolution in the form of the transfer rule.
pub(super) fn observed_guard(resolution: Option<&GuardResolution>) -> ObservedMintGuard<'_> {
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

// formal: blocked — Read the stored fence and refuse a negative one. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_exact_retire_group_requires_every_key_settled
pub(super) fn fence(row: &Document) -> Result<u64, WriterError> {
    u64::try_from(integer(row, "op_fence")?)
        .map_err(|_| WriterError::Invalid("stored origin fence"))
}

// formal: blocked — Decode the stored origin. A row without all three origin fields has none. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_migration_and_producer_rows_share_schema_keys_and_shards
pub(super) fn native_origin(row: &Document) -> Result<Option<Origin>, WriterError> {
    if ["resource_kind", "resource_id", "op_id"]
        .iter()
        .all(|field| !row.contains_key(field))
    {
        return Ok(None);
    }
    let id = string(row, "resource_id")?.to_owned();
    let resource = match string(row, "resource_kind")? {
        "sandbox" => DebtResource::Sandbox(SandboxId(id)),
        "workspace" => DebtResource::Workspace(WorkspaceId(id)),
        "agent" => DebtResource::Agent(AgentId(id)),
        _ => return Err(WriterError::Invalid("stored resource kind")),
    };
    let origin = Origin {
        resource,
        op_id: string(row, "op_id")?.to_owned(),
        sandbox_id: SandboxId(string(row, "sandbox_id")?.to_owned()),
        owner_id: SubjectId::new(string(row, "owner_id")?),
        op_fence: fence(row)?,
        write_fence: fence(row)?,
    };
    origin.validate()?;
    Ok(Some(origin))
}

impl OutboxDebtStore {
    /// The canonical phase and receipt validator for one referenced debt row.
    // formal: blocked — Validate the row, its source guard and then its resolution on the same session through debt_is_settled, undispatched_guard_settles and external_settlement. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_exact_retire_group_requires_every_key_settled
    pub(in crate::store) async fn reference_settled(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: Option<&Origin>,
    ) -> Result<bool, WriterError> {
        verify_stored_identity(row)?;
        if !debt_is_settled(status(row)?) {
            return Ok(false);
        }
        let origin = native_origin(row)?;
        if validate_state(row, kind(row)?, origin.as_ref()).is_err() {
            return Ok(false);
        }
        if let Some(source_key) = source_guard(row)? {
            let Some(source) = self.read(tx, source_key).await? else {
                return Ok(false);
            };
            if !linked_guard_matches(&source, row).unwrap_or(false) {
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
                self.transferred_settlement(
                    tx,
                    row,
                    retirement,
                    &decode(link)?,
                    string(successor, "key")?,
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
            }) => {
                self.transferred_settlement(tx, row, retirement, &link, &successor_key)
                    .await
            }
            Some(GuardResolution::RollbackActivated) | None => external_settlement_is_valid(row),
        }
    }

    // formal: core — Read the successor on the same session and require the recorded retirement. | cma_sandbox_ops::outbox_debt_settlement_rules::debt_successor
    async fn transferred_settlement(
        &self,
        tx: &mut ClientSession,
        source: &Document,
        retirement: Option<&Origin>,
        link: &RetireLink,
        successor_key: &str,
    ) -> Result<bool, WriterError> {
        let Some(successor) = self.read(tx, successor_key).await? else {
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
        if !linked_guard_matches(source, &successor).unwrap_or(false) {
            return Ok(false);
        }
        external_settlement_is_valid(&successor)
    }

    // formal: blocked — Compare the sealed groups and classify each reference in order through no_effect_proof and same_debt_kind. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_no_effect_requires_every_scoped_retirement_proof
    pub(super) async fn check_retirement_groups(
        &self,
        tx: &mut ClientSession,
        retire: &Origin,
        parent: &Document,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError> {
        let sealed = optional_document(parent, "retirement_expected_debt_groups")?
            .ok_or(WriterError::Invalid(
                "missing sealed retirement debt groups",
            ))
            .and_then(decode::<ExpectedDebtGroups>)?;
        if &sealed != expected {
            return Err(WriterError::DuplicateConflict);
        }
        let mut result = SettlementGate {
            missing: Vec::new(),
            unresolved: Vec::new(),
        };
        let groups = [
            (CREDENTIAL, &expected.credential),
            (CompensationDebtKind::ChannelUnbind, &expected.channel),
            (CompensationDebtKind::HomeStorageRelease, &expected.home),
        ];
        let proofs = match parent.get("retirement_no_effect_proofs") {
            None => Vec::new(),
            Some(value) => {
                mongodb::bson::deserialize_from_bson::<Vec<RetirementNoEffectProof>>(value.clone())
                    .map_err(|_| WriterError::Invalid("retirement no-effect proofs"))?
            }
        };
        for (kind_expected, group) in groups {
            let references = match group {
                ExpectedDebtGroup::NoEffect { evidence_id } => {
                    nonempty(evidence_id)?;
                    let claims = proofs.iter().map(no_effect_claim).collect::<Vec<_>>();
                    let expected = NoEffectClaim {
                        kind: kind_expected,
                        evidence: evidence_id,
                        owner: retire.owner_id.as_str(),
                        sandbox: retire.sandbox_id.as_str(),
                        link: plan_link(&retire.op_id, retire.op_fence),
                    };
                    match no_effect_proof(&claims, expected) {
                        NoEffectProof::Proved => {}
                        NoEffectProof::Missing => result.missing.push(evidence_id.clone()),
                        NoEffectProof::Unresolved => result.unresolved.push(evidence_id.clone()),
                    }
                    continue;
                }
                ExpectedDebtGroup::Debts { debts } if debt_has_payable_targets(debts.len()) => {
                    debts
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
                let Some(row) = self.read(tx, &reference.key).await? else {
                    result.missing.push(reference.key.clone());
                    continue;
                };
                if !self
                    .retirement_reference_settled(tx, &row, retire, reference)
                    .await?
                {
                    result.unresolved.push(reference.key.clone());
                }
            }
        }
        Ok(result)
    }

    // formal: core — Read the referenced row's fields in their order and refuse at the first one of another owner, Sandbox, fence or kind. | cma_sandbox_ops::outbox_payable_mint_rules::payable_scope_field
    async fn retirement_reference_settled(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retire: &Origin,
        reference: &DebtRef,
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
        self.reference_settled(tx, row, Some(retire)).await
    }

    // formal: core — Check every debt of the owner on the same session. | cma_sandbox_ops::outbox_debt_settlement_rules::debt_is_settled
    pub(super) async fn check_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        nonempty(owner.as_str())?;
        let mut result = SettlementGate {
            missing: Vec::new(),
            unresolved: Vec::new(),
        };
        let mut rows = debt_rows::owner_debts(&self.rows, owner.as_str(), tx).await?;
        while let Some(row) = rows.next(tx).await.transpose()? {
            if !self.reference_settled(tx, &row, None).await? {
                result.unresolved.push(string(&row, "_id")?.to_owned());
            }
        }
        Ok(result)
    }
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
