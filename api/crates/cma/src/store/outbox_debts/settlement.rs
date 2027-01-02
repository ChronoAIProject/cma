use cma_core_store::outbox_settlement_rules::{
    reference_settlement_action, transferred_debt_authority, ReferenceSettlementAction as Action,
    ReferenceSettlementStage as Stage, SettlementAuthority,
};

use super::row_state::{guard_resolution, linked_guard_matches, source_guard, validate_state};
pub(super) use super::stored_identity::verify_stored_identity;
use super::worker::kind;
use super::writer::reference_matches_retirement;
use super::*;

mod payable_mint;

fn read_payload(row: &Document) -> Result<&Document, WriterError> {
    row.get_document("payload")
        .map_err(|_| WriterError::Invalid("stored debt payload"))
}

fn external_settlement_is_valid(row: &Document) -> Result<bool, WriterError> {
    if status(row)? != SETTLED {
        return Ok(false);
    }
    let Some(settlement) = optional_document(row, "settlement")? else {
        return Ok(false);
    };
    integer(settlement, "at_ms")?;
    let evidence = string(settlement, "evidence_id")?;
    if evidence.starts_with(super::credential_expiry::EVIDENCE_PREFIX)
        || settlement.contains_key(super::credential_expiry::RECEIPT)
    {
        return super::credential_expiry::valid_receipt(row, settlement);
    }
    let payload = super::row_state::decode_payload(row, kind(row)?, native_origin(row)?.as_ref());
    Ok(match payload {
        Ok(DebtPayload::HomeReservation(reservation)) => {
            let Some(finality) = optional_document(settlement, "reservation_finality")?
                .map(decode::<HomeReservationFinality>)
                .transpose()?
            else {
                return Ok(false);
            };
            string(settlement, "evidence_id")? == finality.evidence_id
                && super::row_state::validate_reservation_finality(&reservation, &finality).is_ok()
        }
        Ok(DebtPayload::MigratedCredential {
            unobserved: true, ..
        })
        | Err(_) => false,
        Ok(DebtPayload::HomeGroup(targets)) => settlement
            .get_array("home_group_finality")
            .ok()
            .and_then(|proof| {
                mongodb::bson::deserialize_from_bson::<Vec<HomeReleaseFinality>>(Bson::Array(
                    proof.clone(),
                ))
                .ok()
            })
            .is_some_and(|proof| {
                row.get_str("debt_key").is_ok_and(|key| {
                    super::worker::valid_home_group_finality(key, &targets, &proof)
                }) && settlement.get_str("evidence_id").ok() == Some(proof[0].evidence_id.as_str())
            }),
        Ok(_) => {
            !settlement.contains_key("reservation_finality")
                && !settlement.contains_key("home_group_finality")
        }
    })
}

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
    async fn verify_guard_preemption(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        retire: &Origin,
        parent: &Document,
    ) -> Result<(), WriterError> {
        let first = guard.origin.write_fence + 1;
        let Some(evidence) = optional_document(parent, "retirement_preemption")? else {
            return if first == retire.op_fence {
                Ok(())
            } else {
                Err(WriterError::Superseded)
            };
        };
        let proof: RetirementPreemption = decode(evidence)?;
        if proof.predecessor_op_id != guard.origin.op_id
            || proof.predecessor_write_fence != guard.origin.write_fence
            || proof.retire_op_id != retire.op_id
            || proof.retire_fence != retire.op_fence
        {
            return Err(WriterError::Superseded);
        }
        let mut reserved = std::collections::BTreeSet::new();
        for reference in proof.reserved_debts {
            if !(first..retire.op_fence).contains(&reference.origin_fence) {
                return Err(WriterError::Invalid("retirement reservation fence"));
            }
            let row = self
                .read(tx, &reference.key)
                .await?
                .ok_or(WriterError::Missing)?;
            verify_stored_identity(&row)?;
            if native_origin(&row)?.is_some()
                || kind(&row)? != reference.kind
                || fence(&row)? != reference.origin_fence
                || string(&row, "sandbox_id")? != retire.sandbox_id.as_str()
                || string(&row, "owner_id")? != retire.owner_id.as_str()
            {
                return Err(WriterError::Invalid("retirement reservation identity"));
            }
            reserved.insert(reference.origin_fence);
        }
        if reserved.len() as u64 != retire.op_fence - first {
            return Err(WriterError::Invalid(
                "incomplete retirement reservation proof",
            ));
        }
        Ok(())
    }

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
        let link = RetireLink::from(retire);
        let mint = prepared(&row)?.map(|identity| identity.target(guard.mint_key.as_str()));
        let stat = status(&row)?;
        let resolution = guard_resolution(&row)?;
        let mut extra = Vec::new();
        for target in targets {
            if matches!(target, CredentialTarget::Mint { mint_op_id, .. } if mint_op_id == guard.mint_key.as_str())
            {
                if mint.as_ref() != Some(target) {
                    return Err(WriterError::DuplicateConflict);
                }
            } else {
                extra.push(target.clone());
            }
        }
        let mut debts = vec![original];
        let mut source_guard = None;
        let mut resolve = None;
        match (stat, resolution) {
            (GUARD, None) => {
                self.verify_guard_preemption(tx, guard, retire, parent)
                    .await?;
                if let Some(mint) = mint {
                    extra.push(mint);
                    source_guard = Some(guard.debt_key.as_str());
                    resolve = Some(GuardResolution::TransferredTo {
                        retirement: link,
                        successor_key: successor.key.clone(),
                    });
                } else {
                    resolve = Some(GuardResolution::DispatchNeverReserved {
                        retirement: Some(link),
                    });
                }
            }
            (
                SETTLED,
                Some(GuardResolution::TransferredTo {
                    retirement,
                    successor_key,
                }),
            ) if retirement == link && successor_key == successor.key => {
                extra.push(mint.ok_or(WriterError::Invalid("transferred mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
            }
            (SETTLED, Some(GuardResolution::DispatchNeverReserved { retirement }))
                if mint.is_none()
                    && retirement.as_ref().is_none_or(|recorded| recorded == &link) => {}
            (
                PENDING | SETTLED | OutboxStatus::DeadLetter,
                Some(GuardResolution::RollbackActivated),
            ) if mint.is_some() => {}
            (SETTLED, Some(GuardResolution::GuardClearedOnSuccess)) => {
                extra.push(mint.ok_or(WriterError::Invalid("successful mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
                self.link_successful_guard(tx, guard, &row, &link, &successor.key)
                    .await?;
            }
            _ => return Err(WriterError::Superseded),
        }
        if !extra.is_empty() {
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

    async fn link_successful_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        retirement: &RetireLink,
        key: &str,
    ) -> Result<(), WriterError> {
        let successor = doc! {"retirement": encode(retirement)?, "key": key};
        if let Some(existing) = optional_document(row, "retirement_successor")? {
            return if existing == &successor {
                Ok(())
            } else {
                Err(WriterError::DuplicateConflict)
            };
        }
        let mut filter = guard.envelope()?;
        filter.extend(doc! {
            "status": SETTLED.as_str(),
            "guard_resolution": encode(&GuardResolution::GuardClearedOnSuccess)?,
            "retirement_successor": {"$exists": false},
        });
        let result = self
            .rows
            .update_one(filter, doc! {"$set": {"retirement_successor": successor}})
            .session(tx)
            .await?;
        if result.matched_count != 1 {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}

pub(super) fn fence(row: &Document) -> Result<u64, WriterError> {
    u64::try_from(integer(row, "op_fence")?)
        .map_err(|_| WriterError::Invalid("stored origin fence"))
}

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

// formal: no decision — Borrow the original operation, owner, Sandbox and fence of this debt.
fn settlement_authority(origin: &Origin) -> SettlementAuthority<'_> {
    SettlementAuthority {
        resource: origin.resource.settlement_resource(),
        op_id: &origin.op_id,
        fence: origin.op_fence,
        owner_id: origin.owner_id.as_str(),
        sandbox_id: origin.sandbox_id.as_str(),
    }
}

// formal: open — The stage and mint rules choose the next reached read. Full synchronous qualification remains open at the inherited native origin and prepared identity validators.
fn never_reserved_settlement(
    row: &Document,
    link: Option<&RetireLink>,
    retirement: Option<&Origin>,
) -> Result<bool, WriterError> {
    let decide = reference_settlement_action::<PreparedMintIdentity, WriterError>;
    let payload = read_payload(row)?;
    if !matches!(
        decide(Stage::NeverReservedKind(kind(row)?)),
        Action::VerifyNeverReservedMint
    ) {
        return Ok(false);
    }
    let mint = native_origin(row)?.map(|origin| origin.mint_guard_key(payload));
    if !matches!(
        decide(Stage::NeverReservedMint(mint)),
        Action::ReadNeverReservedPrepared
    ) {
        return Ok(false);
    }
    match decide(Stage::NeverReservedPrepared(prepared(row)?, link)) {
        Action::Pending => Ok(false),
        Action::Settled => Ok(true),
        Action::VerifyNeverReservedLink(recorded) => {
            let original_fence = fence(row)?;
            let requested = retirement.map(|retire| (retire.op_fence, retire.op_id.as_str()));
            Ok(matches!(
                decide(Stage::NeverReservedLink {
                    original_fence,
                    recorded: (recorded.fence, recorded.op_id.as_str()),
                    requested,
                }),
                Action::Settled
            ))
        }
        _ => unreachable!("unreserved mint selects its retirement link"),
    }
}

impl OutboxDebtStore {
    /// The canonical phase and receipt validator for one referenced debt row.
    // formal: blocked — Qualify the row and any original source or successor on the same session in read order. | async MongoDB reads and BSON decoding | reference_settlement_action selects the next read, and transferred_debt_authority qualifies the actual successor. | outbox::debt_store_mongo_tests::d1_outbox_successful_guard_requires_verified_retirement_successor
    pub(in crate::store) async fn reference_settled(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: Option<&Origin>,
    ) -> Result<bool, WriterError> {
        verify_stored_identity(row)?;
        let decide = reference_settlement_action::<&Document, WriterError>;
        if !matches!(decide(Stage::Phase(status(row)?)), Action::ValidateState) {
            return Ok(false);
        }
        let origin = native_origin(row)?;
        let state = validate_state(row, kind(row)?, origin.as_ref());
        if !matches!(decide(Stage::State(state)), Action::ReadSourceKey) {
            return Ok(false);
        }
        if let Action::ReadSource(source_key) = decide(Stage::SourceKey(source_guard(row)?)) {
            let source = match reference_settlement_action(Stage::SourceRead(
                self.read(tx, source_key).await,
            )) {
                Action::CheckSource(source) => source,
                Action::ReadFailed(error) => return Err(error),
                Action::Pending => return Ok(false),
                _ => unreachable!("source read selects the original row or its outcome"),
            };
            let linked = linked_guard_matches(&source, row);
            if !matches!(decide(Stage::SourceLinked(linked)), Action::ReadResolution) {
                return Ok(false);
            }
        }
        let resolution = guard_resolution(row)?;
        match decide(Stage::Resolution(resolution.as_ref())) {
            Action::ReadSuccessfulSuccessor => {
                let observed = optional_document(row, "retirement_successor")?;
                let Action::DecodeSuccessfulSuccessor(successor) =
                    decide(Stage::SuccessfulSuccessor(observed))
                else {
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
            Action::ReadNeverReservedPayload(link) => {
                never_reserved_settlement(row, link, retirement)
            }
            Action::ReadTransferred(link, key) => {
                self.transferred_settlement(tx, row, retirement, link, key)
                    .await
            }
            Action::ReadExternalReceipt => external_settlement_is_valid(row),
            _ => unreachable!("resolution selects a settlement route"),
        }
    }

    // formal: blocked — Read the linked successor on the caller's session and qualify its original custody before reading its receipt. | async MongoDB lookup and BSON decoding | The authority and stage rules require the original link, matching destination scope and reverse link before receipt validation. | outbox::debt_store_mongo_tests::d1_outbox_successful_guard_requires_verified_retirement_successor
    async fn transferred_settlement(
        &self,
        tx: &mut ClientSession,
        source: &Document,
        retirement: Option<&Origin>,
        link: &RetireLink,
        successor_key: &str,
    ) -> Result<bool, WriterError> {
        let successor = match reference_settlement_action(Stage::TransferredSuccessor(
            self.read(tx, successor_key).await,
        )) {
            Action::DecodeTransferredSuccessor(successor) => successor,
            Action::ReadFailed(error) => return Err(error),
            Action::Pending => return Ok(false),
            _ => unreachable!("successor read selects the original row or its outcome"),
        };
        let destination = native_origin(&successor)?;
        let requested = retirement.map(settlement_authority);
        if !transferred_debt_authority(
            destination.as_ref().map(settlement_authority),
            link,
            requested,
        ) {
            return Ok(false);
        }
        let linked = linked_guard_matches(source, &successor);
        if !matches!(
            reference_settlement_action::<(), WriterError>(Stage::TransferredSourceLinked(linked)),
            Action::ReadExternalReceipt
        ) {
            return Ok(false);
        }
        external_settlement_is_valid(&successor)
    }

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
                    let mut matching = proofs.iter().filter(|proof| proof.kind == kind_expected);
                    match (matching.next(), matching.next()) {
                        (None, _) => result.missing.push(evidence_id.clone()),
                        (Some(proof), None)
                            if proof.evidence_id == *evidence_id
                                && proof.owner_id == retire.owner_id
                                && proof.sandbox_id == retire.sandbox_id
                                && proof.op_id == retire.op_id
                                && proof.origin_fence == retire.op_fence => {}
                        _ => result.unresolved.push(evidence_id.clone()),
                    }
                    continue;
                }
                ExpectedDebtGroup::Debts { debts } if !debts.is_empty() => debts,
                ExpectedDebtGroup::Debts { .. } => {
                    return Err(WriterError::Invalid("empty retirement group"))
                }
            };
            for reference in references {
                if reference.kind != kind_expected || !digest(&reference.key) {
                    return Err(WriterError::Invalid("retirement debt reference"));
                }
                let Some(row) = self.read(tx, &reference.key).await? else {
                    result.missing.push(reference.key.clone());
                    continue;
                };
                if string(&row, "owner_id")? != retire.owner_id.as_str()
                    || string(&row, "sandbox_id")? != retire.sandbox_id.as_str()
                    || fence(&row)? != reference.origin_fence
                    || kind(&row)? != reference.kind
                    || !reference_matches_retirement(&row, retire)?
                    || !self.reference_settled(tx, &row, Some(retire)).await?
                {
                    result.unresolved.push(reference.key.clone());
                }
            }
        }
        Ok(result)
    }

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
        let mut rows = self
            .rows
            .find(doc! {"owner_id": owner.as_str()})
            .session(&mut *tx)
            .await?;
        while let Some(row) = rows.next(tx).await.transpose()? {
            if !self.reference_settled(tx, &row, None).await? {
                result.unresolved.push(string(&row, "_id")?.to_owned());
            }
        }
        Ok(result)
    }
}
