use super::*;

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
    string(settlement, "evidence_id")?;
    Ok(!matches!(
        super::worker::decode_payload(row, kind(row)?, native_origin(row)?.as_ref())?,
        DebtPayload::MigratedCredential {
            unobserved: true,
            ..
        }
    ))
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

fn guard_resolution(row: &Document) -> Result<Option<GuardResolution>, WriterError> {
    optional_document(row, "guard_resolution")?
        .map(decode)
        .transpose()
}

impl OutboxDebtStore {
    pub(super) async fn transfer(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        retire: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
    ) -> Result<RetireCredentialGroup, WriterError> {
        let row = self.read_guard(tx, guard).await?;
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
            (GUARD, None) if guard.origin.write_fence.checked_add(1) == Some(retire.op_fence) => {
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
            self.put_pending(
                tx,
                retire,
                &PendingIntent::CredentialRevoke(extra),
                source_guard,
                now_ms,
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

pub(super) fn kind(row: &Document) -> Result<CompensationDebtKind, WriterError> {
    match string(row, "kind")? {
        "credential_revoke" => Ok(CREDENTIAL),
        "channel_unbind" => Ok(CompensationDebtKind::ChannelUnbind),
        "home_storage_release" => Ok(CompensationDebtKind::HomeStorageRelease),
        _ => Err(WriterError::Invalid("stored debt kind")),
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

pub(super) fn verify_stored_identity(row: &Document) -> Result<(), WriterError> {
    let sandbox = string(row, "sandbox_id")?;
    string(row, "owner_id")?;
    let debt_kind = kind(row)?;
    let origin_fence = fence(row)?;
    let key = if let Some(origin) = native_origin(row)? {
        origin.debt_key(debt_kind)
    } else {
        // A historical row has a defined debt key but no admitted operation ID.
        cma_service_migrations::lifecycle_v2::debt_key(sandbox, debt_kind.as_str(), origin_fence)
    };
    if string(row, "_id")? != key
        || string(row, "debt_key")? != key
        || integer(row, "shard_id")? != i64::from(sandbox_shard_id(sandbox))
        || integer(row, "attempts")? < 0
    {
        return Err(WriterError::Invalid("stored debt envelope"));
    }
    integer(row, "created_at_ms")?;
    integer(row, "next_attempt_at_ms")?;
    status(row)?;
    Ok(())
}

impl OutboxDebtStore {
    async fn reference_settled(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: Option<&Origin>,
    ) -> Result<bool, WriterError> {
        verify_stored_identity(row)?;
        if status(row)? != SETTLED {
            return Ok(false);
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
                if prepared(row)?.is_some() {
                    return Ok(false);
                }
                if let Some(link) = link {
                    if link.fence <= fence(row)?
                        || !digest(string(row, "_id")?)
                        || nonempty(&link.op_id).is_err()
                    {
                        return Ok(false);
                    }
                    if let Some(retire) = retirement {
                        return Ok(link == RetireLink::from(retire));
                    }
                }
                Ok(true)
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

    async fn transferred_settlement(
        &self,
        tx: &mut ClientSession,
        source: &Document,
        retirement: Option<&Origin>,
        link: &RetireLink,
        successor_key: &str,
    ) -> Result<bool, WriterError> {
        let Some(source_origin) = native_origin(source)? else {
            return Ok(false);
        };
        let Some(successor) = self.read(tx, successor_key).await? else {
            return Ok(false);
        };
        verify_stored_identity(&successor)?;
        if kind(source)? != CREDENTIAL || kind(&successor)? != CREDENTIAL {
            return Ok(false);
        }
        let Some(destination) = native_origin(&successor)? else {
            return Ok(false);
        };
        let source_payload = read_payload(source)?;
        let mint_key = source_origin.key_tree().credential_issuance_key();
        let expected = prepared(source)?
            .ok_or(WriterError::Invalid("transferred mint reservation"))?
            .target(mint_key.as_str());
        let DebtPayload::Credentials(targets) =
            super::worker::decode_payload(&successor, CREDENTIAL, Some(&destination))?
        else {
            return Ok(false);
        };
        Ok(source_origin.op_fence < link.fence
            && RetireLink::from(&destination) == *link
            && retirement.is_none_or(|retire| {
                RetireLink::from(retire) == link.clone()
                    && retire.resource == destination.resource
                    && retire.owner_id == destination.owner_id
                    && retire.sandbox_id == destination.sandbox_id
            })
            && source_origin.resource == destination.resource
            && source_origin.sandbox_id == destination.sandbox_id
            && source_origin.owner_id == destination.owner_id
            && source_payload.get_str("mint_op_id").ok() == Some(mint_key.as_str())
            && successor.get_str("source_guard").ok() == Some(string(source, "_id")?)
            && targets.contains(&expected)
            && external_settlement_is_valid(&successor)?)
    }

    pub(super) async fn check_retirement_groups(
        &self,
        tx: &mut ClientSession,
        retire: &Origin,
        parent: &Document,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError> {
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
                if reference.kind != kind_expected
                    || reference.origin_fence > retire.op_fence
                    || !digest(&reference.key)
                {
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

    pub(super) async fn acknowledge_released_slots(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        nonempty(owner.as_str())?;
        // The caller has already acquired the owner admission fence in this
        // transaction. Reading its durable revision here binds the offset to
        // that same owner serialization and refuses an ownerless shortcut.
        let owner_ledger = self
            .owner_admissions
            .find_one(doc! {"_id": owner.as_str()})
            .session(&mut *tx)
            .await?
            .ok_or(WriterError::Superseded)?;
        if integer(&owner_ledger, "fence")? < 0 {
            return Err(WriterError::Invalid("owner admission fence"));
        }
        let released = doc! {
            "owner": owner.as_str(), "owner_slot_released": true,
            "quota_release_acknowledgement": {"$exists": false},
        };
        let mut rows = self.sandboxes.find(released.clone())
            .projection(doc! {"_id": 1, "op_lease": 1, "record.work.next_fence": 1, "revision": 1, "status": 1})
            .session(&mut *tx).await?;
        let mut acknowledged = 0;
        while let Some(row) = rows.next(tx).await.transpose()? {
            let id = string(&row, "_id")?;
            let (fence, op_id) = match optional_document(&row, "op_lease")? {
                Some(lease) => {
                    let fence = fence(lease)?;
                    match check_fence(&self.sandboxes, tx, id, fence).await? {
                        FenceCheck::Current => {}
                        FenceCheck::StaleFence => return Err(WriterError::StaleFence),
                        FenceCheck::Superseded => return Err(WriterError::Superseded),
                    }
                    (signed(fence)?, Bson::from(string(lease, "op_id")?))
                }
                None => {
                    // U4 publishes the released flag on historical Failed rows
                    // and advances their old next_fence without an op lease.
                    if string(&row, "status")? != "failed" {
                        return Err(WriterError::Invalid("released slot authority"));
                    }
                    let work = row
                        .get_document("record")
                        .ok()
                        .and_then(|record| record.get_document("work").ok())
                        .ok_or(WriterError::Invalid("historical release fence"))?;
                    let next = integer(work, "next_fence")?;
                    if next <= 1 {
                        return Err(WriterError::Invalid("historical release fence"));
                    }
                    (next - 1, Bson::Null)
                }
            };
            let mut filter = released.clone();
            filter.insert("_id", id);
            filter.insert("revision", integer(&row, "revision")?);
            filter.insert(
                "op_lease",
                row.get("op_lease").cloned().unwrap_or(Bson::Null),
            );
            let result = self
                .sandboxes
                .update_one(
                    filter,
                    doc! {"$set": {
                        "quota_release_acknowledgement": {"origin_fence": fence, "op_id": op_id},
                    }},
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(WriterError::Superseded);
            }
            acknowledged += 1;
        }
        Ok(acknowledged)
    }
}
