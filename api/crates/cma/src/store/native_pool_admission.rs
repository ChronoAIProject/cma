//! The allocation writer and collector serialize on one configuration document.
use layer3_adapter::{
    agent_sandbox::{
        NativePoolAdmissionFence, NativePoolAllocation, NativePoolAuditRequest, NativePoolBinding,
    },
    AdapterError, HomeVolumeScope,
};
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    ClientSession, Collection, Database,
};

mod dispatch_audit;

use super::{
    commit_transaction, durability::majority_collection, member_write_diagnostics::driver_code,
    sandbox_mongo::start_transaction_with_phase, schema::DOCUMENT_SCHEMA_VERSION,
    settings::SETTINGS, transaction_terminal::GuardedTerminal as _, CommitOutcome,
};

const KIND: &str = "native_pool_admission";
mod allocation_retry;

pub(crate) struct MongoNativePoolAdmission {
    rows: Collection<Document>,
    database: Database,
    scope: HomeVolumeScope,
    deployment: String,
    audit_principal: Option<String>,
}

struct Intent {
    gate: String,
    prefix: String,
}

struct SessionStartFailure {
    phase: &'static str,
    code: Option<i32>,
}

impl Intent {
    fn permit(&self) -> String {
        format!("{}:{}", self.prefix, uuid::Uuid::new_v4().simple())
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
            audit_principal: None,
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
        })
    }

    pub(super) async fn session(&self) -> layer3_adapter::Result<ClientSession> {
        self.open_session().await.map_err(|failure| {
            tracing::info!(
                phase = failure.phase,
                driver_code = failure.code,
                "Native pool admission transaction could not open"
            );
            unavailable()
        })
    }

    async fn open_session(&self) -> Result<ClientSession, SessionStartFailure> {
        let mut session = self
            .database
            .client()
            .start_session()
            .await
            .map_err(|error| SessionStartFailure {
                phase: "client_session",
                code: driver_code(&error),
            })?;
        start_transaction_with_phase(&mut session)
            .await
            .map_err(|failure| SessionStartFailure {
                phase: failure.phase,
                code: driver_code(&failure.error),
            })?;
        Ok(session)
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

#[async_trait::async_trait]
impl NativePoolAdmissionFence for MongoNativePoolAdmission {
    fn records_dispatch_audit(&self) -> bool {
        self.audit_principal.is_some()
    }

    async fn append_dispatch_audit(
        &self,
        permit: &str,
        writer: &str,
        request: &NativePoolAuditRequest,
    ) -> layer3_adapter::Result<()> {
        self.record_audit_request(permit, writer, request).await
    }

    async fn finish_dispatch_send(
        &self,
        permit: &str,
        writer: &str,
        audit_id: &str,
        sequence: i64,
    ) -> layer3_adapter::Result<()> {
        self.finish_audit_send(permit, writer, audit_id, sequence)
            .await
    }

    async fn seal_dispatch_audit(
        &self,
        permit: &str,
        writer: &str,
        sequence: i64,
    ) -> layer3_adapter::Result<()> {
        self.seal_audit_history(permit, writer, sequence).await
    }

    async fn reserve(
        &self,
        allocation: &NativePoolAllocation<'_>,
    ) -> layer3_adapter::Result<String> {
        self.reserve_allocation(self.intent(allocation)?).await
    }

    async fn reserve_target(&self, config_sha256: &str) -> layer3_adapter::Result<String> {
        let gate = self.gate(config_sha256)?;
        self.reserve_intent(Intent {
            prefix: format!("{gate}:target-dispatch"),
            gate,
        })
        .await
    }

    async fn selected(
        &self,
        permit: &str,
        binding: &NativePoolBinding,
    ) -> layer3_adapter::Result<()> {
        let mut filter = dispatch_audit::dispatched(permit);
        filter.insert("gate", self.gate(&binding.config_sha256)?);
        filter.extend(dispatch_audit::ready_for_settlement());
        let result = self.rows.update_one(filter,
            doc! {"$set":{"state":"selected","pool_uid":&binding.uid,"template_uid":&binding.template_uid}})
            .await.map_err(|_| unavailable())?;
        if result.matched_count != 1 {
            return Err(invalid());
        }
        Ok(())
    }

    async fn release(&self, permit: &str) -> layer3_adapter::Result<()> {
        let mut session = self.session().await?;
        let outcome = self.remove_permit(permit, &mut session).await;
        finish(&mut session, outcome).await
    }

    async fn claimed(
        &self,
        allocation: &NativePoolAllocation<'_>,
        binding: &NativePoolBinding,
        permit: Option<&str>,
    ) -> layer3_adapter::Result<()> {
        let intent = self.intent(allocation)?;
        if allocation.config_sha256 != binding.config_sha256 {
            return Err(invalid());
        }
        let mut session = self.session().await?;
        let outcome = self
            .finish_claim(&intent, binding, permit, &mut session)
            .await;
        finish(&mut session, outcome).await
    }

    async fn close_for_retirement(
        &self,
        binding: &NativePoolBinding,
    ) -> layer3_adapter::Result<bool> {
        let gate = self.gate(&binding.config_sha256)?;
        let pool = doc! {"pool_uid":&binding.uid,"template_uid":&binding.template_uid};
        let mut session = self.session().await?;
        let target =
            super::native_warm_pools::target_writes::exact_cold_target(&self.deployment, binding);
        let targets =
            majority_collection::<Document>(&self.database, super::native_warm_pools::COLLECTION);
        match targets
            .find_one(target)
            .projection(doc! {"_id":1})
            .session(&mut session)
            .await
        {
            Ok(Some(_)) => return finish(&mut session, Ok(false)).await,
            Ok(None) => (),
            Err(_) => return finish(&mut session, Err(unavailable())).await,
        }
        let result = self
            .rows
            .update_one(
                doc! {
                    "_id":&gate,
                    "document_schema_version":exact(DOCUMENT_SCHEMA_VERSION),
                    "active":exact(0_i64),
                    "$or":[
                        {"state":exact("open")},
                        {"state":exact("retiring"),"binding":exact(pool.clone())},
                    ],
                },
                doc! {
                    "$set":{"state":"retiring","binding":pool},
                    "$setOnInsert":{"document_schema_version":DOCUMENT_SCHEMA_VERSION,"active":0_i64},
                },
            )
            .upsert(true)
            .session(&mut session)
            .await;
        match result {
            Ok(result) => {
                finish(
                    &mut session,
                    Ok(result.matched_count == 1 || result.upserted_id.is_some()),
                )
                .await
            }
            Err(error) if super::sandbox_mongo::is_duplicate_key(&error) => {
                session.abort_guarded().await.map_err(|_| unavailable())?;
                Ok(false)
            }
            Err(_) => finish(&mut session, Err(unavailable())).await,
        }
    }

    async fn retirement_closed(&self, binding: &NativePoolBinding) -> layer3_adapter::Result<bool> {
        self.rows
            .find_one(doc! {
                "_id":self.gate(&binding.config_sha256)?,
                "document_schema_version":exact(DOCUMENT_SCHEMA_VERSION),
                "state":exact("retiring"), "active":exact(0_i64),
                "binding":exact(doc! {"pool_uid":&binding.uid,"template_uid":&binding.template_uid}),
            })
            .projection(doc! {"_id":1})
            .await
            .map(|row| row.is_some())
            .map_err(|_| unavailable())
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
