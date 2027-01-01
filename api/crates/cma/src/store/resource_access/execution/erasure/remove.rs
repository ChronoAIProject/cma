use super::removal_rules::{abort_removal, confirmed_removal};
use super::*;
use cma_access::execution_erasure::{
    erasure_barrier_matches, erasure_barrier_updated, erasure_effect, erasure_effects_complete,
    erasure_effects_deleted, erasure_family_count_matches, erasure_family_scan,
    erasure_ids_deleted, erasure_member_generation, erasure_member_removable,
    erasure_operation_observed, erasure_operation_removable, member_erasure, ErasureEffect,
    ErasureEffectIdentity, ErasureMemberGeneration, ErasureMemberIdentity, MemberErasure,
};
use mongodb::{Collection, Database};
use std::collections::BTreeMap;

pub(in crate::store) struct Scope<'a> {
    pub subject: &'a str,
    pub sandboxes: &'a [&'a str],
    pub organization_sandboxes: &'a [&'a str],
}

#[derive(Debug, thiserror::Error)]
pub(in crate::store) enum EraseError {
    #[error("execution authority still requires the records")]
    Retained,
    #[error("execution erasure evidence is inconsistent")]
    Corrupt,
    #[error("execution erasure cohort exceeds its transaction limit")]
    Capacity,
    #[error("execution erasure transaction outcome is unresolved")]
    Unresolved,
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

type Deleted = BTreeMap<&'static str, u64>;

#[cfg(test)]
mod transaction_tests;

// formal: core — Stage the selected execution removal and publish its counts through the checked commit result. | store::resource_access::execution::erasure::removal_rules::confirmed_removal
pub(in crate::store) async fn erase(
    db: &Database,
    collection: &'static str,
    id: &str,
    scope: &Scope<'_>,
) -> Result<Deleted, EraseError> {
    let collections = Collections::from_database(db);
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    let plan = Removal {
        collections: &collections,
        scope,
    };
    let result = plan.remove(collection, id, &mut session).await;
    finish_removal(&mut session, result).await
}

// formal: core — Abort on the actual staging error and release its result only after a confirmed commit. | MongoDB transaction | Preserve the original staging error and pass the actual commit verdict and complete counts to the checked rule. | store::resource_access::execution::erasure::removal_rules::confirmed_removal
async fn finish_removal(
    session: &mut ClientSession,
    result: Result<Deleted, EraseError>,
) -> Result<Deleted, EraseError> {
    if abort_removal(&result) {
        let _ = session.abort_guarded().await;
        return result;
    }
    let deleted = result?;
    confirmed_removal(commit_transaction(session).await, deleted).ok_or(EraseError::Unresolved)
}

struct Removal<'a> {
    collections: &'a Collections,
    scope: &'a Scope<'a>,
}

impl Removal<'_> {
    async fn remove(
        &self,
        name: &str,
        id: &str,
        session: &mut ClientSession,
    ) -> Result<Deleted, EraseError> {
        let collections = self.collections;
        let collection = match name {
            MEMBERS => &collections.members,
            EFFECTS => &collections.effects,
            GRANTS => &collections.grants,
            OPERATIONS => &collections.operations,
            _ => return Err(EraseError::Corrupt),
        };
        let Some(row) = find_row(collection, id, session).await? else {
            return Ok(Deleted::new());
        };
        let keys = read_attribution(&row)?;
        if !self.owns(&keys) && !self.actor(&keys) {
            return Err(EraseError::Retained);
        }
        match name {
            MEMBERS => self.remove_member(&row, &keys, session).await,
            EFFECTS => {
                let effect = records::read_effect(&row).map_err(invalid)?;
                let parent = find_row(
                    &collections.members,
                    effect.permission.intent.registration.as_str(),
                    session,
                )
                .await?
                .ok_or(EraseError::Corrupt)?;
                if parent.get(ERASURE_KEYS) != row.get(ERASURE_KEYS) {
                    return Err(EraseError::Corrupt);
                }
                self.remove_member(&parent, &keys, session).await
            }
            OPERATIONS => {
                let operation = records::read_operation(&row).map_err(invalid)?;
                self.remove_family(&operation.key.family.origin, &keys, session)
                    .await
            }
            GRANTS => {
                let origin = id.strip_prefix("grant_receipt:").unwrap_or(id);
                let origin = wire::Digest::new(origin).map_err(|_| EraseError::Corrupt)?;
                self.remove_family(&origin, &keys, session).await
            }
            _ => Err(EraseError::Corrupt),
        }
    }

    // formal: blocked — Project the retained keys and check the actual owner scope in Access. | cross-crate call | Access proves owns_erasure_sandbox. This function passes it the retained keys, the subject and the Sandboxes of the erasure. | store::resource_access::execution::mongo_tests::direct_erasure::indexed_execution_erasure_preserves_foreign_grants_and_is_idempotent
    fn owns(&self, keys: &records::ErasureKeys) -> bool {
        let keys = keys.retained_keys();
        cma_access::execution_erasure::owns_erasure_sandbox(
            &keys,
            self.scope.subject,
            self.scope.sandboxes,
        )
    }

    // formal: blocked — Project the retained keys and check the actual organization scope in Access. | cross-crate call | Access proves matches_erasure_actor. This function passes it the retained keys, the subject and the organization Sandboxes of the erasure. | store::resource_access::execution::mongo_tests::direct_erasure::indexed_execution_erasure_preserves_foreign_grants_and_is_idempotent
    fn actor(&self, keys: &records::ErasureKeys) -> bool {
        let keys = keys.retained_keys();
        cma_access::execution_erasure::matches_erasure_actor(
            &keys,
            self.scope.subject,
            self.scope.organization_sandboxes,
        )
    }

    // formal: open — member_erasure proves the deletion selection. The MongoDB read, settlement, barrier write and deletion order still needs a boundary check.
    async fn remove_member(
        &self,
        row: &Document,
        keys: &records::ErasureKeys,
        session: &mut ClientSession,
    ) -> Result<Deleted, EraseError> {
        let member = records::read_member(row).map_err(invalid)?;
        let record_barrier = match member_erasure(
            self.owns(keys),
            member.basis.family(),
            member.permit.is_some(),
        ) {
            MemberErasure::Family(family) => {
                return self.remove_family(&family.origin, keys, session).await
            }
            MemberErasure::Retained => return Err(EraseError::Retained),
            MemberErasure::Individual { record_barrier } => record_barrier,
        };
        self.require_settled_effects(&member, row, session).await?;
        if record_barrier {
            self.record_erased_member(&member, session).await?;
        }
        let mut deleted = Deleted::new();
        self.remove_members(
            vec![member.registration.as_str().to_owned()],
            u64::from(member.effect_count),
            &mut deleted,
            session,
        )
        .await?;
        Ok(deleted)
    }

    // formal: blocked — Read retained effects in ordinal order. | MongoDB async cursor and BSON | erasure_effect proves identity, sequence and settlement refusal in order. erasure_effects_complete proves the final count. | store::resource_access::execution::mongo_tests::direct_erasure::independent_execution_erasure_waits_for_provider_settlement
    async fn require_settled_effects(
        &self,
        member: &ExecutionRecordV1,
        member_row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), EraseError> {
        let mut effects = self
            .collections
            .effects
            .find(doc! {"registration":member.registration.as_str()})
            .sort(doc! {"ordinal":1})
            .limit(i64::from(member.effect_count) + 1)
            .session(&mut *session)
            .await?;
        let mut ordinal = 0;
        let member_identity = ErasureMemberIdentity {
            registration: &member.registration,
            basis: &member.basis,
            member: &member.member,
            effect_count: member.effect_count,
        };
        while let Some(row) = effects.next(&mut *session).await.transpose()? {
            ordinal += 1;
            let effect = records::read_effect(&row).map_err(invalid)?;
            let intent = &effect.permission.intent;
            let same_attribution = row.get(ERASURE_KEYS) == member_row.get(ERASURE_KEYS);
            let outcome = effect
                .observations
                .last()
                .map(|observation| observation.outcome);
            match erasure_effect(
                ErasureEffectIdentity {
                    registration: &intent.registration,
                    grant: &intent.grant,
                    execution: &intent.execution,
                },
                member_identity,
                same_attribution,
                effect.permission.ledger_sequence.get(),
                ordinal,
                outcome,
            ) {
                ErasureEffect::Settled => {}
                ErasureEffect::Corrupt => return Err(EraseError::Corrupt),
                ErasureEffect::Retained => return Err(EraseError::Retained),
            }
        }
        if !erasure_effects_complete(ordinal, member.effect_count) {
            return Err(EraseError::Corrupt);
        }
        Ok(())
    }

    async fn record_erased_member(
        &self,
        member: &ExecutionRecordV1,
        session: &mut ClientSession,
    ) -> Result<(), EraseError> {
        let id = &member
            .barrier
            .as_ref()
            .ok_or(EraseError::Retained)?
            .request
            .revocation
            .operation_id;
        let raw = find_row(&self.collections.operations, id.as_str(), session)
            .await?
            .ok_or(EraseError::Corrupt)?;
        let mut operation = records::read_operation(&raw).map_err(invalid)?;
        if !matches!(operation.phase, RevocationPhaseV1::Effective { .. }) {
            return Err(EraseError::Retained);
        }
        let request = member.barrier_request(&operation).map_err(invalid)?;
        if !erasure_barrier_matches(
            member.epoch,
            operation.epoch,
            member.barrier.as_ref().map(|barrier| &barrier.request),
            &request,
            member.completion.is_some(),
        ) || !operation.erased_ordinals.insert(member.ordinal)
        {
            return Err(EraseError::Corrupt);
        }
        let updated = self
            .collections
            .operations
            .update_one(
                doc! {"_id":id.as_str(),"phase":"effective"},
                records::update_record(records::operation_document(&operation).map_err(invalid)?),
            )
            .session(&mut *session)
            .await?;
        if !erasure_barrier_updated(updated.matched_count) {
            return Err(EraseError::Corrupt);
        }
        Ok(())
    }

    async fn remove_family(
        &self,
        origin: &wire::Digest,
        selected: &records::ErasureKeys,
        session: &mut ClientSession,
    ) -> Result<Deleted, EraseError> {
        let collections = self.collections;
        let receipt_id = records::grant_receipt_id(origin);
        let raw = find_row(&collections.grants, origin.as_str(), session).await?;
        let receipt = find_row(&collections.grants, &receipt_id, session).await?;
        let control = records::grant_pair(origin, raw.as_ref(), receipt.as_ref())
            .map_err(invalid)?
            .ok_or(EraseError::Corrupt)?;
        let keys = read_attribution(&raw.ok_or(EraseError::Corrupt)?)?;
        if !self.owns(&keys) || !same_scope(selected, &keys) {
            return Err(EraseError::Retained);
        }
        if matches!(control.state, GrantStateV1::Closing { .. }) {
            return Err(EraseError::Retained);
        }
        // Only keyed controls are eligible. Their writers always index all
        // subsequent revocation operations, even when admission is disabled.
        let operations = self.family_operations(&control, &keys, session).await?;
        let (registrations, effect_count) = self
            .family_members(&control, &keys, &operations, session)
            .await?;
        let mut deleted = Deleted::new();
        self.remove_members(registrations, effect_count, &mut deleted, session)
            .await?;
        remove_ids(&collections.operations, operations, &mut deleted, session).await?;
        remove_ids(
            &collections.grants,
            vec![origin.as_str().to_owned(), receipt_id],
            &mut deleted,
            session,
        )
        .await?;
        Ok(deleted)
    }

    // formal: blocked — Collect the members of one family only while every row may be removed. | MongoDB async cursor | Access proves erasure_family_scan, erasure_member_generation, erasure_member_removable and erasure_family_count_matches. This function reads the rows and their settled effects in order. | store::resource_access::execution::mongo_tests::direct_erasure::indexed_execution_erasure_preserves_foreign_grants_and_is_idempotent
    async fn family_members(
        &self,
        control: &GrantControlV1,
        keys: &records::ErasureKeys,
        operations: &[String],
        session: &mut ClientSession,
    ) -> Result<(Vec<String>, u64), EraseError> {
        let rows = &self.collections.members;
        let mut cursor = rows
            .find(doc! {"family_origin": control.key.origin.as_str()})
            .limit(erasure_family_scan(0).query_limit)
            .session(&mut *session)
            .await?;
        let mut ids = Vec::new();
        let mut effect_count = 0;
        let mut current_members = 0;
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            if !erasure_family_scan(ids.len()).accepts_row {
                return Err(EraseError::Capacity);
            }
            let member = records::read_member(&row).map_err(invalid)?;
            let family = member.basis.family().ok_or(EraseError::Corrupt)?;
            let generation = erasure_member_generation(family, &control.key);
            if generation == ErasureMemberGeneration::Foreign {
                return Err(EraseError::Corrupt);
            }
            let barrier_operation = member
                .barrier
                .as_ref()
                .map(|barrier| barrier.request.revocation.operation_id.as_str());
            if !erasure_member_removable(
                &read_attribution(&row)?.retained_keys(),
                &keys.retained_keys(),
                barrier_operation,
                operations,
            ) {
                return Err(EraseError::Corrupt);
            }
            self.require_settled_effects(&member, &row, session).await?;
            effect_count += u64::from(member.effect_count);
            if generation == ErasureMemberGeneration::Current {
                current_members += 1;
            }
            ids.push(member.registration.as_str().to_owned());
        }
        if !erasure_family_count_matches(
            current_members,
            control.members,
            matches!(control.state, GrantStateV1::Open),
        ) {
            return Err(EraseError::Corrupt);
        }
        Ok((ids, effect_count))
    }

    // formal: blocked — Collect the operations of one family only while every row may be removed and is effective. | MongoDB async cursor | Access proves erasure_family_scan, erasure_operation_removable and erasure_operation_observed. This function reads the rows in order and keeps an operation that is not effective. | store::resource_access::execution::mongo_tests::direct_erasure::indexed_execution_erasure_preserves_foreign_grants_and_is_idempotent
    async fn family_operations(
        &self,
        control: &GrantControlV1,
        keys: &records::ErasureKeys,
        session: &mut ClientSession,
    ) -> Result<Vec<String>, EraseError> {
        let rows = &self.collections.operations;
        let mut cursor = rows
            .find(doc! {SHARE:control.key.share_id.as_str()})
            .limit(erasure_family_scan(0).query_limit)
            .session(&mut *session)
            .await?;
        let mut ids = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            if !erasure_family_scan(ids.len()).accepts_row {
                return Err(EraseError::Capacity);
            }
            let operation = records::read_operation(&row).map_err(invalid)?;
            let removable = erasure_operation_removable(&operation.key, &control.key, || {
                Ok::<_, EraseError>(same_scope(&read_attribution(&row)?, keys))
            })?;
            if !removable {
                return Err(EraseError::Corrupt);
            }
            if !matches!(operation.phase, RevocationPhaseV1::Effective { .. }) {
                return Err(EraseError::Retained);
            }
            ids.push(operation.key.operation_id.as_str().to_owned());
        }
        let closing_operation = match &control.state {
            GrantStateV1::Closed { operation } => Some(operation.as_str()),
            _ => None,
        };
        if !erasure_operation_observed(closing_operation, &ids) {
            return Err(EraseError::Corrupt);
        }
        Ok(ids)
    }

    async fn remove_members(
        &self,
        ids: Vec<String>,
        expected_effects: u64,
        deleted: &mut Deleted,
        session: &mut ClientSession,
    ) -> Result<(), EraseError> {
        if !ids.is_empty() {
            let count = self
                .collections
                .effects
                .delete_many(doc! {"registration":{"$in": &ids}})
                .session(&mut *session)
                .await?
                .deleted_count;
            if !erasure_effects_deleted(count, expected_effects) {
                return Err(EraseError::Corrupt);
            }
            if count > 0 {
                deleted.insert(EFFECTS, count);
            }
        }
        remove_ids(&self.collections.members, ids, deleted, session).await
    }
}

async fn find_row(
    collection: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, EraseError> {
    Ok(collection
        .find_one(doc! {"_id":id})
        .session(session)
        .await?)
}

async fn remove_ids(
    collection: &Collection<Document>,
    ids: Vec<String>,
    deleted: &mut Deleted,
    session: &mut ClientSession,
) -> Result<(), EraseError> {
    if ids.is_empty() {
        return Ok(());
    }
    let count = collection
        .delete_many(doc! {"_id":{"$in": &ids}})
        .session(session)
        .await?
        .deleted_count;
    if !erasure_ids_deleted(count, ids.len()) {
        return Err(EraseError::Corrupt);
    }
    let name = COLLECTIONS
        .iter()
        .copied()
        .find(|name| *name == collection.name())
        .ok_or(EraseError::Corrupt)?;
    deleted.insert(name, count);
    Ok(())
}

fn read_attribution(row: &Document) -> Result<records::ErasureKeys, EraseError> {
    let document = row
        .get_document(ERASURE_KEYS)
        .map_err(|_| EraseError::Retained)?;
    mongodb::bson::deserialize_from_document(document.clone()).map_err(|_| EraseError::Corrupt)
}

// formal: blocked — Compare the retained family scope using the decoded key projections. | cross-crate call | Access proves same_erasure_scope. This function passes it the retained keys of both records. | store::resource_access::execution::mongo_tests::direct_erasure::indexed_execution_erasure_preserves_foreign_grants_and_is_idempotent
fn same_scope(left: &records::ErasureKeys, right: &records::ErasureKeys) -> bool {
    cma_access::execution_erasure::same_erasure_scope(&left.retained_keys(), &right.retained_keys())
}

fn invalid(_: ExecutionError) -> EraseError {
    EraseError::Corrupt
}
