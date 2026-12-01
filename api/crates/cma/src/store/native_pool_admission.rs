//! The allocation writer and collector serialize on one configuration document.
use crate::sandbox::worker::fenced_timeout::OperationContext;
#[cfg(test)]
use layer3_adapter::agent_sandbox::{NativePoolAdmissionFence, NativePoolAuditRequest};
use layer3_adapter::{
    agent_sandbox::{NativePoolAllocation, NativePoolBinding},
    AdapterError, HomeVolumeScope,
};
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    ClientSession, Collection, Database,
};

mod dispatch_audit;

use super::{
    commit_transaction, durability::majority_collection, schema::DOCUMENT_SCHEMA_VERSION,
    settings::SETTINGS, transaction_terminal::GuardedTerminal as _, CommitOutcome,
};

const KIND: &str = "native_pool_admission";
mod allocation_retry;
mod named;
mod session;

tokio::task_local! {
    pub(crate) static COLD_CREATE_LEASE: OperationContext;
}

pub(crate) struct MongoNativePoolAdmission {
    rows: Collection<Document>,
    database: Database,
    scope: HomeVolumeScope,
    deployment: String,
    audit_recording: Option<dispatch_audit::Recording>,
}

struct Intent {
    gate: String,
    prefix: String,
    named: Option<NamedPermit>,
}

struct NamedPermit {
    context: OperationContext,
    selection: bool,
}

impl Intent {
    fn permit(&self) -> String {
        let suffix = self.named.as_ref().map_or_else(
            || uuid::Uuid::new_v4().simple().to_string(),
            |named| {
                let effect = if named.selection {
                    "native-pool-selection-permit"
                } else {
                    "native-claim-permit"
                };
                named
                    .context
                    .keys()
                    .supervisor_operation_key(effect)
                    .to_string()
            },
        );
        format!("{}:{suffix}", self.prefix)
    }
}

enum RegisterError {
    Gate(MongoError),
    Permit(MongoError),
}

impl RegisterError {
    fn into_adapter(self) -> AdapterError {
        match self {
            Self::Gate(error) => gate_error(error),
            Self::Permit(_) => unavailable(),
        }
    }
}

impl MongoNativePoolAdmission {
    pub(crate) fn cold_pool_scope(&self) -> HomeVolumeScope {
        self.scope.clone()
    }

    pub(crate) fn for_sandbox_store(
        store: &super::MongoSandboxStore,
        authority: &str,
        namespace: &str,
        deployment: &str,
    ) -> layer3_adapter::Result<Self> {
        // Work publication can write the Sandbox lease in this transaction.
        // The session must come from the client that owns that collection.
        let database = store.client.database(&store.sandboxes.namespace().db);
        Self::open(&database, authority, namespace, deployment)
    }

    fn open(
        database: &Database,
        authority: &str,
        namespace: &str,
        deployment: &str,
    ) -> layer3_adapter::Result<Self> {
        let scope = HomeVolumeScope::from_authority(
            "native-pool-admission-v1",
            &[authority, namespace, deployment],
        )?;
        Ok(Self {
            rows: majority_collection(database, SETTINGS),
            database: database.clone(),
            scope,
            deployment: deployment.into(),
            audit_recording: None,
        })
    }

    fn gate(&self, sha256: &str) -> layer3_adapter::Result<String> {
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(invalid());
        }
        let digest =
            layer2_core::profiles::content_digest(&(&self.scope, sha256)).map_err(|_| invalid())?;
        Ok(format!("{KIND}:{digest}"))
    }

    fn intent(&self, allocation: &NativePoolAllocation<'_>) -> layer3_adapter::Result<Intent> {
        let generation = i64::try_from(allocation.generation).map_err(|_| invalid())?;
        if generation < 1
            || allocation.sandbox_id.is_empty()
            || allocation.sandbox_id.len() > 256
            || allocation.sandbox_id.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let gate = self.gate(allocation.config_sha256)?;
        let identity =
            layer2_core::profiles::content_digest(&(&gate, allocation.sandbox_id, generation))
                .map_err(|_| invalid())?;
        Ok(Intent {
            gate,
            prefix: format!("{KIND}:dispatch:{identity}"),
            named: None,
        })
    }

    /// The target row itself holds retirement once this transaction commits.
    /// Writing the same gate orders publication against the collector's close.
    pub(super) async fn fence_target_publication(
        &self,
        sha256: &str,
        session: &mut ClientSession,
    ) -> layer3_adapter::Result<()> {
        self.rows
            .update_one(
                open_gate(&self.gate(sha256)?),
                doc! {
                    "$setOnInsert":{"document_schema_version":DOCUMENT_SCHEMA_VERSION,"state":"open","active":0_i64},
                    "$inc":{"target_publications":1_i64},
                },
            )
            .upsert(true)
            .session(session)
            .await
            .map_err(gate_error)?;
        Ok(())
    }

    async fn reserve_intent(&self, intent: Intent) -> layer3_adapter::Result<String> {
        let permit = intent.permit();
        let mut session = self.session().await?;
        let outcome = self
            .register(&intent, &permit, &mut session)
            .await
            .map_err(RegisterError::into_adapter);
        finish(&mut session, outcome).await?;
        Ok(permit)
    }

    async fn register(
        &self,
        intent: &Intent,
        permit: &str,
        session: &mut ClientSession,
    ) -> Result<(), RegisterError> {
        let authority = if let Some(named) = intent.named.as_ref() {
            let ctx = &named.context;
            let identity = self.fence_cold_permit(ctx, session).await?;
            if self
                .reuse_cold_permit(intent, permit, &identity, ctx.lease.op_fence, session)
                .await?
            {
                return Ok(());
            }
            Some(identity)
        } else {
            None
        };
        // A close and a reservation must write the same document, including on
        // first insertion. A majority-committed intent is required before I/O.
        let mut gate = open_gate(&intent.gate);
        gate.insert(
            "active",
            doc! {"$type":"long","$gte":0_i64,"$not":{"$type":"array"}},
        );
        self.rows.update_one(gate, doc! {
            "$setOnInsert": {"document_schema_version":DOCUMENT_SCHEMA_VERSION,"state":"open"},
            "$inc":{"active":1_i64},
        }).upsert(true).session(&mut *session).await.map_err(RegisterError::Gate)?;
        let mut row = doc! {
            "_id":permit, "document_schema_version":DOCUMENT_SCHEMA_VERSION,
            "kind":KIND, "gate":&intent.gate,"state":"dispatched",
        };
        if let Some(authority) = authority {
            row.insert("named_allocation", authority);
            row.insert(
                "named_write_fence",
                i64::try_from(
                    intent
                        .named
                        .as_ref()
                        .expect("named authority")
                        .context
                        .lease
                        .op_fence,
                )
                .map_err(|error| RegisterError::Permit(MongoError::custom(error)))?,
            );
        }
        let history = self
            .new_audit_history()
            .map_err(|error| RegisterError::Permit(MongoError::custom(error)))?;
        if let Some(history) = history {
            row.insert("dispatch_audit", history);
        }
        self.rows
            .insert_one(row)
            .session(session)
            .await
            .map_err(RegisterError::Permit)?;
        Ok(())
    }

    async fn decrement(
        &self,
        gate: &str,
        removed: u64,
        session: &mut ClientSession,
    ) -> layer3_adapter::Result<()> {
        let removed = i64::try_from(removed).map_err(|_| invalid())?;
        if removed == 0 {
            return Ok(());
        }
        let mut filter = open_gate(gate);
        filter.insert(
            "active",
            doc! {"$gte":removed,"$type":"long","$not":{"$type":"array"}},
        );
        let result = self
            .rows
            .update_one(filter, doc! {"$inc":{"active":-removed}})
            .session(session)
            .await
            .map_err(|_| unavailable())?;
        if result.matched_count != 1 {
            return Err(invalid());
        }
        Ok(())
    }

    async fn remove_permit(
        &self,
        permit: &str,
        session: &mut ClientSession,
    ) -> layer3_adapter::Result<()> {
        let mut filter = dispatch_audit::dispatched(permit);
        filter.extend(dispatch_audit::ready_for_settlement());
        let row = self
            .rows
            .find_one_and_delete(filter)
            .session(&mut *session)
            .await
            .map_err(|_| unavailable())?;
        if let Some(row) = row {
            self.decrement(row.get_str("gate").map_err(|_| invalid())?, 1, session)
                .await?;
        } else if self
            .rows
            .find_one(dispatch_audit::dispatched(permit))
            .projection(doc! {"_id":1})
            .session(session)
            .await
            .map_err(|_| unavailable())?
            .is_some()
        {
            return Err(invalid());
        }
        Ok(())
    }

    async fn finish_claim(
        &self,
        intent: &Intent,
        binding: &NativePoolBinding,
        permit: Option<&str>,
        session: &mut ClientSession,
    ) -> layer3_adapter::Result<()> {
        if let Some(permit) = permit {
            self.remove_permit(permit, session).await?;
        }
        // Only the selected observations can be released by a Claim readback.
        // Another attempt that may still dispatch survives a successful retry.
        let selected = self
            .rows
            .delete_many(doc! {
                // The two delimiters bound one allocation's attempts in the _id index.
                "_id":{"$gte":format!("{}:", intent.prefix),"$lt":format!("{};", intent.prefix)},
                "kind":KIND, "gate":&intent.gate,"state":"selected",
                "pool_uid":&binding.uid, "template_uid":&binding.template_uid,
                "document_schema_version":DOCUMENT_SCHEMA_VERSION,
            })
            .session(&mut *session)
            .await
            .map_err(|_| unavailable())?;
        self.decrement(&intent.gate, selected.deleted_count, session)
            .await
    }
}

fn open_gate(gate: &str) -> Document {
    doc! {"_id":gate, "document_schema_version":exact(DOCUMENT_SCHEMA_VERSION),"state":exact("open")}
}

fn exact(value: impl Into<mongodb::bson::Bson>) -> Document {
    doc! {"$eq":value.into(),"$not":{"$type":"array"}}
}

pub(super) async fn finish<T>(
    session: &mut ClientSession,
    outcome: layer3_adapter::Result<T>,
) -> layer3_adapter::Result<T> {
    let value = match outcome {
        Ok(value) => value,
        Err(error) => {
            session.abort_guarded().await.map_err(|_| unavailable())?;
            return Err(error);
        }
    };
    match commit_transaction(session).await {
        CommitOutcome::Committed => Ok(value),
        _ => Err(unavailable()),
    }
}

fn gate_error(error: mongodb::error::Error) -> AdapterError {
    if super::sandbox_mongo::is_duplicate_key(&error) {
        AdapterError::Unavailable("native pool admission is held or changed concurrently".into())
    } else {
        unavailable()
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("native pool admission authority is invalid".into())
}

fn unavailable() -> AdapterError {
    AdapterError::Unavailable("native pool admission store is unavailable".into())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod named_permit_tests {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
    use layer2_core::operation_keys::DeterministicKeyTree;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::SandboxId;

    #[test]
    fn cold_permit_keeps_original_identity_across_takeover() {
        let sandbox_id = SandboxId("fixture-permit".into());
        let context = OperationContext {
            sandbox_id: sandbox_id.clone(),
            resource: OperationResource::Sandbox,
            lease: ActiveOpLease::successor(
                None,
                "create:fixture-permit".into(),
                MajorOpKind::ProvisionSandbox,
                "fixture-owner".into(),
                0,
            )
            .unwrap(),
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox_id.as_str()),
                claim: None,
                controller: None,
            },
        };
        let mut intent = Intent {
            gate: "fixture-gate".into(),
            prefix: "fixture-prefix".into(),
            named: Some(NamedPermit {
                context,
                selection: false,
            }),
        };
        let claimed = intent.permit();
        let named = intent.named.as_mut().unwrap();
        named.context.lease = named
            .context
            .lease
            .take_over("fixture-successor".into(), 6_000)
            .unwrap();
        named.context.owner_epoch += 1;
        assert_eq!(intent.permit(), claimed);
        intent.named.as_mut().unwrap().selection = true;
        assert_ne!(intent.permit(), claimed);
    }
}
