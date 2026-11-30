//! The authority row and leader lease serialize before-write permits with revocation and takeover.
use layer2_core::{operation_keys::DeterministicKeyTree, StoreError};
use layer3_adapter::{
    agent_sandbox::{ColdPoolMutation, ColdPoolOperation, ColdPoolResponse, NativePoolBinding},
    HomeVolumeScope,
};
use mongodb::{
    bson::{self, doc, DateTime, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

use super::{
    malformed,
    mutation_mode::{authority, authority_id},
    sweep_fence, unavailable, MongoColdPoolRetirements, SweepLease, VERSION,
};
use crate::store::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};

const LIMIT: usize = 32;

fn dispatch_key(
    scope: &HomeVolumeScope,
    binding: &NativePoolBinding,
    operation: ColdPoolOperation,
    namespace: &str,
    resource_version: &str,
    fence: u64,
    sequence: u64,
) -> Result<String, StoreError> {
    let pool = layer3_adapter::provider_request_digest(&(scope, namespace, binding))
        .map_err(|_| malformed())?;
    let action = match operation {
        ColdPoolOperation::MarkerPatch => "cold_pool_marker_patch",
        ColdPoolOperation::PoolDelete => "cold_pool_delete",
        ColdPoolOperation::TemplateDelete => "cold_pool_template_delete",
    };
    let operation_id = format!("{action}:{pool}");
    let target =
        layer3_adapter::provider_request_digest(&(operation.name_uid(binding), resource_version))
            .map_err(|_| malformed())?;
    Ok(DeterministicKeyTree::new(pool, operation_id, fence)
        .provider_mutation_key(action, &target, sequence)
        .to_string())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attempt {
    pub request: ColdPoolMutation,
    pub authorization_epoch: i64,
    pub principal: String,
    pub lease_owner: String,
    pub lease_generation: i64,
    pub settled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_observation: Option<ColdPoolResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ColdPoolResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absence_confirmed_at: Option<DateTime>,
}

impl Attempt {
    pub(super) fn accepted(&self, operation: ColdPoolOperation) -> bool {
        self.request.operation == operation
            && self
                .response
                .as_ref()
                .is_some_and(|receipt| receipt.accepted(operation))
    }

    fn valid_for(&self, binding: &NativePoolBinding) -> bool {
        let operation = self.request.operation;
        if !self.request.valid_for(binding)
            || self.authorization_epoch <= 0
            || self.principal.is_empty()
            || self.lease_owner.is_empty()
            || self.lease_generation <= 0
            || self
                .initial_observation
                .as_ref()
                .is_some_and(|observation| {
                    !observation.valid_for(&self.request)
                        || observation.confirmed_rejection
                        || observation.accepted(operation)
                })
        {
            return false;
        }
        let absence_confirmed = self.absence_confirmed_at.is_some();
        match &self.response {
            Some(response)
                if response.accepted(operation) && operation != ColdPoolOperation::MarkerPatch =>
            {
                response.valid_for(&self.request) && self.settled == absence_confirmed
            }
            _ if absence_confirmed => false,
            None => !self.settled,
            Some(response) if !response.valid_for(&self.request) => false,
            Some(response) if response.confirmed_rejection => self.settled,
            Some(response) => self.settled && response.accepted(operation),
        }
    }
}

pub(super) fn attempts(
    row: &Document,
    binding: &NativePoolBinding,
) -> Result<Vec<Attempt>, StoreError> {
    let history = row
        .get_array("mutation_attempts")
        .map_err(|_| malformed())?;
    let history: Vec<Attempt> =
        bson::deserialize_from_bson(bson::Bson::Array(history.clone())).map_err(|_| malformed())?;
    let mut ids = std::collections::BTreeSet::new();
    if history.len() > LIMIT
        || history.iter().any(|attempt| {
            !attempt.valid_for(binding) || !ids.insert(attempt.request.audit_id.as_str())
        })
    {
        return Err(malformed());
    }
    if let Some(keys) = row.get("mutation_dispatch_keys") {
        for (id, key) in keys.as_document().ok_or_else(malformed)? {
            let attempt = history
                .iter()
                .find(|entry| entry.request.audit_id == *id)
                .ok_or_else(malformed)?;
            let request = &attempt.request;
            let rebuilt = ColdPoolMutation::from_dispatch_key(
                binding,
                request.operation,
                &request.namespace,
                &request.resource_version,
                key.as_str().ok_or_else(malformed)?,
            )
            .map_err(|_| malformed())?;
            if rebuilt != *request {
                return Err(malformed());
            }
        }
    }
    let mut unresolved = history.iter().filter(|attempt| !attempt.settled);
    match (
        row.get("pending_mutation"),
        unresolved.next(),
        unresolved.next(),
    ) {
        (None, None, None) => Ok(history),
        (Some(bson::Bson::String(id)), Some(attempt), None) if id == &attempt.request.audit_id => {
            Ok(history)
        }
        _ => Err(malformed()),
    }
}

impl MongoColdPoolRetirements {
    pub(crate) async fn admit_dispatch(
        &self,
        scope: &HomeVolumeScope,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
    ) -> Result<Option<String>, StoreError> {
        self.authorize_dispatch(scope, lease, binding, operation, |sequence| {
            let key = dispatch_key(
                scope,
                binding,
                operation,
                namespace,
                resource_version,
                u64::try_from(lease.generation).map_err(|_| malformed())?,
                sequence,
            )?;
            let request = ColdPoolMutation::from_dispatch_key(
                binding,
                operation,
                namespace,
                resource_version,
                &key,
            )
            .map_err(|_| malformed())?;
            Ok((request, Some(key)))
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn authorize_mutation(
        &self,
        scope: &HomeVolumeScope,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
    ) -> Result<bool, StoreError> {
        if !request.valid_for(binding) {
            return Err(malformed());
        }
        self.authorize_dispatch(scope, lease, binding, request.operation, |_| {
            Ok((request.clone(), None))
        })
        .await
        .map(|key| key.is_some())
    }

    async fn authorize_dispatch(
        &self,
        scope: &HomeVolumeScope,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        prepare: impl FnOnce(u64) -> Result<(ColdPoolMutation, Option<String>), StoreError>,
    ) -> Result<Option<String>, StoreError> {
        let mut session = self
            .database
            .client()
            .start_session()
            .await
            .map_err(|_| unavailable("open cold pool mutation transaction"))?;
        start_transaction(&mut session)
            .await
            .map_err(|_| unavailable("start cold pool mutation transaction"))?;
        let result = self
            .append(scope, lease, binding, operation, prepare, &mut session)
            .await;
        match result {
            Ok(Some(key)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(key)),
                CommitOutcome::Retry(_) | CommitOutcome::Failed(_) | CommitOutcome::Unknown(_) => {
                    Err(unavailable("confirm cold pool mutation journal commit"))
                }
            },
            other => {
                let _ = session.abort_guarded().await;
                other
            }
        }
    }

    async fn append(
        &self,
        scope: &HomeVolumeScope,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        prepare: impl FnOnce(u64) -> Result<(ColdPoolMutation, Option<String>), StoreError>,
        session: &mut ClientSession,
    ) -> Result<Option<String>, StoreError> {
        let read_error = |_| unavailable("read cold pool mutation journal");
        let write_error = |_| unavailable("write cold pool mutation journal");
        let authority_id = authority_id(scope)?;
        let Some(authority_row) = self
            .rows
            .find_one(doc! {"_id": &authority_id, "journal_deployment": &self.deployment})
            .session(&mut *session)
            .await
            .map_err(read_error)?
        else {
            return Ok(None);
        };
        let Some(authority) =
            authority(&authority_row).filter(|authority| authority.mode.allows(binding))
        else {
            return Ok(None);
        };
        let scope = authority_id.get("mutation_scope").ok_or_else(malformed)?;
        let phase = match operation {
            ColdPoolOperation::MarkerPatch => "marking",
            _ => "removing",
        };
        let filter = doc! {
            "_id": self.identity(binding),
            "binding": bson::serialize_to_document(binding).map_err(|_| malformed())?,
            "document_schema_version": VERSION, "journal_version": 1_i64, "phase": phase,
            "lease_generation": lease.generation, "lease_owner": &lease.lease_owner,
            "$expr": {"$gt": ["$lease_until", "$$NOW"]},
            "pending_mutation": {"$exists": false},
            "$or": [{"journal_scope": {"$exists": false}}, {"journal_scope": scope}],
        };
        let Some(row) = self
            .rows
            .find_one(filter.clone())
            .session(&mut *session)
            .await
            .map_err(read_error)?
        else {
            return Ok(None);
        };
        let history = attempts(&row, binding)?;
        let completed = |operation| {
            history
                .iter()
                .any(|attempt| attempt.settled && attempt.accepted(operation))
        };
        if history.len() >= LIMIT
            || completed(operation)
            || (operation != ColdPoolOperation::MarkerPatch
                && !completed(ColdPoolOperation::MarkerPatch))
            || (operation == ColdPoolOperation::TemplateDelete
                && !completed(ColdPoolOperation::PoolDelete))
        {
            return Ok(None);
        }
        // The append-only history stores the sequence and original sweep fence.
        let (request, key) = prepare(history.len() as u64 + 1)?;
        if history
            .iter()
            .any(|attempt| attempt.request.audit_id == request.audit_id)
        {
            return Ok(None);
        }
        // Actual writes are required here. Snapshot reads alone would permit write skew.
        let authority_filter = doc! {
            "_id": &authority_id, "document_schema_version": VERSION,
            "journal_deployment": &self.deployment,
            "authorization_epoch": authority.epoch, "collector_principal": authority.principal,
            "authorization": authority_row.get_document("authorization").map_err(|_| malformed())?,
        };
        if self
            .rows
            .update_one(authority_filter, doc! {"$inc": {"journal_serial": 1_i64}})
            .session(&mut *session)
            .await
            .map_err(write_error)?
            .modified_count
            != 1
            || self
                .rows
                .update_one(sweep_fence(lease), doc! {"$inc": {"journal_serial": 1_i64}})
                .session(&mut *session)
                .await
                .map_err(write_error)?
                .modified_count
                != 1
        {
            return Ok(None);
        }
        let mut fields = doc! {"pending_mutation": &request.audit_id, "journal_scope": scope};
        let key = if let Some(key) = key {
            fields.insert(format!("mutation_dispatch_keys.{}", request.audit_id), &key);
            key
        } else {
            request.audit_id.clone()
        };
        let entry = bson::serialize_to_document(&Attempt {
            request,
            authorization_epoch: authority.epoch,
            principal: authority.principal.into(),
            lease_owner: lease.lease_owner.clone(),
            lease_generation: lease.generation,
            settled: false,
            initial_observation: None,
            response: None,
            absence_confirmed_at: None,
        })
        .map_err(|_| malformed())?;
        let result = self
            .rows
            .update_one(
                filter,
                doc! {
                    "$set": fields,
                    "$push": {"mutation_attempts": entry},
                },
            )
            .session(session)
            .await
            .map_err(write_error)?;
        Ok((result.modified_count == 1).then_some(key))
    }

    pub(crate) async fn observe_mutation(
        &self,
        scope: &HomeVolumeScope,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
        response: ColdPoolResponse,
    ) -> Result<bool, StoreError> {
        if !response.valid_for(request) {
            return Err(malformed());
        }
        let accepted = response.accepted(request.operation);
        let field = if accepted || response.confirmed_rejection {
            "response"
        } else {
            "initial_observation"
        };
        // A DELETE response alone is provisional, including a foreground 202.
        let settled = response.confirmed_rejection
            || (accepted && request.operation == ColdPoolOperation::MarkerPatch);
        let receipt = bson::serialize_to_document(&response).map_err(|_| malformed())?;
        let mut update = doc! {"$set": {
            format!("mutation_attempts.$.{field}"): receipt, "mutation_attempts.$.settled": settled,
        }};
        if settled {
            update.insert("$unset", doc! {"pending_mutation": ""});
        }
        let mut filter = self.journal_filter(scope, binding)?;
        filter.insert("pending_mutation", &request.audit_id);
        let mut attempt = doc! {
            "request": bson::serialize_to_document(request).map_err(|_| malformed())?,
            "settled": false, "response": {"$exists": false},
        };
        if field == "initial_observation" {
            attempt.insert(field, doc! {"$exists": false});
        }
        filter.insert("mutation_attempts", doc! {"$elemMatch": attempt});
        let result = self
            .rows
            .update_one(filter, update)
            .await
            .map_err(|_| unavailable("save cold pool mutation response"))?;
        Ok(result.modified_count == 1 && accepted)
    }

    pub(crate) async fn marker_confirmed(
        &self,
        scope: &HomeVolumeScope,
        binding: &NativePoolBinding,
    ) -> Result<bool, StoreError> {
        let Some(row) = self.journal_row(scope, binding).await? else {
            return Ok(false);
        };
        Ok(attempts(&row, binding)?
            .iter()
            .any(|attempt| attempt.settled && attempt.accepted(ColdPoolOperation::MarkerPatch)))
    }

    /// Called only after the adapter checks exact named absence and the provider graph.
    pub(crate) async fn confirm_absence(
        &self,
        scope: &HomeVolumeScope,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
    ) -> Result<bool, StoreError> {
        if operation == ColdPoolOperation::MarkerPatch {
            return Err(malformed());
        }
        let Some(row) = self.journal_row(scope, binding).await? else {
            return Ok(false);
        };
        let history = attempts(&row, binding)?;
        let Some(attempt) = history.iter().find(|entry| entry.accepted(operation)) else {
            return Ok(false);
        };
        if attempt.settled {
            return Ok(true);
        }
        let mut filter = self.journal_filter(scope, binding)?;
        filter.insert("pending_mutation", &attempt.request.audit_id);
        filter.insert("mutation_attempts", doc! {"$elemMatch": {
            "request": bson::serialize_to_document(&attempt.request).map_err(|_| malformed())?,
            "response": bson::serialize_to_document(attempt.response.as_ref().ok_or_else(malformed)?).map_err(|_| malformed())?,
            "settled": false,
        }});
        let result = self
            .rows
            .update_one(
                filter,
                doc! {
                    "$set": {"mutation_attempts.$.settled": true},
                    "$currentDate": {"mutation_attempts.$.absence_confirmed_at": true},
                    "$unset": {"pending_mutation": ""},
                },
            )
            .await
            .map_err(|_| unavailable("confirm cold pool definition absence"))?;
        Ok(result.modified_count == 1)
    }

    async fn journal_row(
        &self,
        scope: &HomeVolumeScope,
        binding: &NativePoolBinding,
    ) -> Result<Option<Document>, StoreError> {
        self.rows
            .find_one(self.journal_filter(scope, binding)?)
            .await
            .map_err(|_| unavailable("read cold pool mutation journal"))
    }

    fn journal_filter(
        &self,
        scope: &HomeVolumeScope,
        binding: &NativePoolBinding,
    ) -> Result<Document, StoreError> {
        Ok(doc! {
            "_id": self.identity(binding),
            "binding": bson::serialize_to_document(binding).map_err(|_| malformed())?,
            "document_schema_version": VERSION, "journal_version": 1_i64,
            "journal_scope": bson::serialize_to_bson(scope).map_err(|_| malformed())?,
        })
    }
}
