//! Qualifies native pool permit operations against durable create custody.
use super::*;
use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::agent_sandbox::{
    NativePoolAdmissionFence, NativePoolAuditMode, NativePoolAuditRequest,
};

impl MongoNativePoolAdmission {
    pub(super) async fn fence_cold_permit(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
    ) -> Result<Document, RegisterError> {
        self.fence_cold_permit_with(ctx, doc! {}, session).await
    }

    async fn fence_cold_permit_with(
        &self,
        ctx: &OperationContext,
        binding: Document,
        session: &mut ClientSession,
    ) -> Result<Document, RegisterError> {
        let invalid = |error: &dyn std::fmt::Display| {
            RegisterError::Permit(MongoError::custom(error.to_string()))
        };
        let identity =
            crate::store::sandbox_admission::atomic_create::cold_allocation_dispatch(ctx)
                .map_err(|error| invalid(&error))?;
        let markers =
            crate::store::sandbox_admission::atomic_create::cold_allocation_dispatch_forms(ctx)
                .map_err(|error| invalid(&error))?;
        let phase = crate::store::work_schema::sandbox_phase_filter(
            "provisioning",
            ctx,
            OpExecPhase::Executing,
            true,
        )
        .map_err(|error| invalid(&error))?;
        let sandboxes = self
            .database
            .collection(crate::store::sandbox_mongo::SANDBOXES);
        let outcome = transition_with_fence_where(
            &sandboxes,
            session,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            doc! {"$and": [phase, binding, {"$expr": {"$and": [
                {"$in": ["$op_create_allocation_dispatch", {"$literal": markers}]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            ]}}]},
            doc! {"$inc": {"op_create_native_permit_sequence": 1_i64}},
        )
        .await
        .map_err(|error| match error {
            cma_am_mongo_primitives::guarded::GuardedWriteError::Mongo(error) => {
                RegisterError::Permit(error)
            }
            error => invalid(&error),
        })?;
        if outcome != TransitionOutcome::Applied {
            return Err(invalid(&"native Claim authority no longer holds"));
        }
        Ok(identity)
    }

    pub(super) async fn reuse_cold_permit(
        &self,
        intent: &Intent,
        permit: &str,
        identity: &Document,
        fence: u64,
        session: &mut ClientSession,
    ) -> Result<bool, RegisterError> {
        let refused = || RegisterError::Permit(MongoError::custom("native Claim permit disagrees"));
        let fence = i64::try_from(fence).map_err(|_| refused())?;
        let Some(row) = self
            .rows
            .find_one(doc! {"_id": permit})
            .session(&mut *session)
            .await
            .map_err(RegisterError::Permit)?
        else {
            return Ok(false);
        };
        let previous = row.get_i64("named_write_fence").map_err(|_| refused())?;
        if row.get_str("kind").ok() != Some(KIND)
            || row.get_i64("document_schema_version").ok() != Some(DOCUMENT_SCHEMA_VERSION)
            || row.get_str("gate").ok() != Some(intent.gate.as_str())
            || !(matches!(row.get_str("state"), Ok("dispatched"))
                || intent.named.as_ref().is_some_and(|named| named.selection)
                    && row.get_str("state").ok() == Some("selected"))
            || row.get_document("named_allocation").ok() != Some(identity)
            || !(1..=fence).contains(&previous)
        {
            return Err(refused());
        }
        if previous < fence {
            let update = self
                .rows
                .update_one(
                    doc! {"_id": permit, "named_write_fence": exact(previous)},
                    doc! {"$set": {"named_write_fence": fence}},
                )
                .session(session)
                .await
                .map_err(RegisterError::Permit)?;
            if update.matched_count != 1 {
                return Err(refused());
            }
        }
        Ok(true)
    }
}

#[async_trait::async_trait]
impl NativePoolAdmissionFence for MongoNativePoolAdmission {
    fn dispatch_audit_mode(&self) -> Option<NativePoolAuditMode> {
        self.audit_recording
            .as_ref()
            .map(|recording| recording.mode)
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
        let mut intent = self.intent(allocation)?;
        if let Ok(context) = COLD_CREATE_LEASE.try_with(Clone::clone) {
            if context.sandbox_id.as_str() != allocation.sandbox_id
                || context.runtime_generation != allocation.generation
            {
                return Err(invalid());
            }
            intent.named = Some(NamedPermit {
                context,
                selection: true,
            });
        }
        self.reserve_allocation(intent).await
    }

    async fn reserve_named(
        &self,
        allocation: &NativePoolAllocation<'_>,
        key: &str,
    ) -> layer3_adapter::Result<String> {
        let mut intent = self.intent(allocation)?;
        let ctx = COLD_CREATE_LEASE
            .try_with(Clone::clone)
            .map_err(|_| invalid())?;
        if ctx.sandbox_id.as_str() != allocation.sandbox_id
            || ctx.runtime_generation != allocation.generation
            || key != DeterministicKeyTree::runtime_allocation_name(allocation.sandbox_id)
        {
            return Err(invalid());
        }
        intent.named = Some(NamedPermit {
            context: ctx,
            selection: false,
        });
        self.reserve_allocation(intent).await
    }

    async fn reserve_target(&self, config_sha256: &str) -> layer3_adapter::Result<String> {
        let gate = self.gate(config_sha256)?;
        self.reserve_intent(Intent {
            prefix: format!("{gate}:target-dispatch"),
            gate,
            named: None,
        })
        .await
    }

    async fn selected(
        &self,
        permit: &str,
        binding: &NativePoolBinding,
    ) -> layer3_adapter::Result<()> {
        let mut filter = dispatch_audit::dispatched(permit);
        let gate = self.gate(&binding.config_sha256)?;
        filter.insert("gate", &gate);
        filter.extend(dispatch_audit::ready_for_settlement());
        let fields =
            doc! {"state":"selected","pool_uid":&binding.uid,"template_uid":&binding.template_uid};
        if let Ok(ctx) = COLD_CREATE_LEASE.try_with(Clone::clone) {
            let mut session = self.session().await?;
            let outcome = async {
                let authority = self
                    .fence_cold_permit(&ctx, &mut session)
                    .await
                    .map_err(RegisterError::into_adapter)?;
                let fence = i64::try_from(ctx.lease.op_fence).map_err(|_| invalid())?;
                let filter = doc! {
                    "$and": [
                        {"named_allocation": exact(authority), "named_write_fence": exact(fence)},
                        {"$or": [filter, {
                            "_id": permit, "kind": exact(KIND), "gate": exact(gate),
                            "state": exact("selected"), "pool_uid": exact(binding.uid.as_str()),
                            "template_uid": exact(binding.template_uid.as_str()),
                        }]},
                    ],
                };
                let result = self
                    .rows
                    .update_one(filter, doc! {"$set": fields})
                    .session(&mut session)
                    .await
                    .map_err(|_| unavailable())?;
                if result.matched_count != 1 {
                    return Err(invalid());
                }
                Ok(())
            }
            .await;
            return finish(&mut session, outcome).await;
        }
        let result = self
            .rows
            .update_one(filter, doc! {"$set": fields})
            .await
            .map_err(|_| unavailable())?;
        if result.matched_count != 1 {
            return Err(invalid());
        }
        Ok(())
    }

    async fn release(&self, permit: &str) -> layer3_adapter::Result<()> {
        let mut session = self.session().await?;
        let outcome = async {
            let row = self
                .rows
                .find_one(dispatch_audit::dispatched(permit))
                .session(&mut session)
                .await
                .map_err(|_| unavailable())?;
            if let Some(row) = row
                .as_ref()
                .filter(|row| row.contains_key("named_allocation"))
            {
                let ctx = COLD_CREATE_LEASE
                    .try_with(Clone::clone)
                    .map_err(|_| invalid())?;
                let authority = self
                    .fence_cold_permit(&ctx, &mut session)
                    .await
                    .map_err(RegisterError::into_adapter)?;
                if row.get_document("named_allocation").ok() != Some(&authority)
                    || u64::try_from(row.get_i64("named_write_fence").map_err(|_| invalid())?).ok()
                        != Some(ctx.lease.op_fence)
                {
                    return Err(invalid());
                }
            }
            self.remove_permit(permit, &mut session).await
        }
        .await;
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

    async fn claimed_named(
        &self,
        allocation: &NativePoolAllocation<'_>,
        key: &str,
        binding: &NativePoolBinding,
        permit: Option<&str>,
    ) -> layer3_adapter::Result<()> {
        let mut intent = self.intent(allocation)?;
        let ctx = COLD_CREATE_LEASE
            .try_with(Clone::clone)
            .map_err(|_| invalid())?;
        if ctx.sandbox_id.as_str() != allocation.sandbox_id
            || ctx.runtime_generation != allocation.generation
            || key != DeterministicKeyTree::runtime_allocation_name(allocation.sandbox_id)
            || allocation.config_sha256 != binding.config_sha256
        {
            return Err(invalid());
        }
        intent.named = Some(NamedPermit {
            context: ctx.clone(),
            selection: false,
        });
        let expected = intent.permit();
        if permit.is_some_and(|permit| permit != expected) {
            return Err(invalid());
        }
        let mut session = self.session().await?;
        let outcome = async {
            let original = mongodb::bson::serialize_to_document(binding).map_err(|_| invalid())?;
            let authority = self
                .fence_cold_permit_with(
                    &ctx,
                    doc! {"$expr": {"$eq": [
                        "$record.lifecycle.home.native_pool.request.pool",
                        {"$literal": original},
                    ]}},
                    &mut session,
                )
                .await
                .map_err(RegisterError::into_adapter)?;
            if self
                .reuse_cold_permit(
                    &intent,
                    &expected,
                    &authority,
                    ctx.lease.op_fence,
                    &mut session,
                )
                .await
                .map_err(RegisterError::into_adapter)?
            {
                if permit.is_some() {
                    self.remove_permit(&expected, &mut session).await?;
                } else {
                    // A readback has no send of its own to settle. The original
                    // permit is releasable only when its audit excludes a pending send.
                    let mut settled = dispatch_audit::dispatched(&expected);
                    settled.insert(
                        "dispatch_audit",
                        doc! {"$type": "object", "$not": {"$type": "array"}},
                    );
                    settled.extend(dispatch_audit::ready_for_settlement());
                    let removed = self
                        .rows
                        .delete_one(settled)
                        .session(&mut session)
                        .await
                        .map_err(|_| unavailable())?;
                    self.decrement(&intent.gate, removed.deleted_count, &mut session)
                        .await?;
                }
            }
            self.finish_claim(&intent, binding, None, &mut session)
                .await
        }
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
        let target = crate::store::native_warm_pools::target_writes::exact_cold_target(
            &self.deployment,
            binding,
        );
        let targets = majority_collection::<Document>(
            &self.database,
            crate::store::native_warm_pools::COLLECTION,
        );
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
            Err(error) if crate::store::sandbox_mongo::is_duplicate_key(&error) => {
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

#[cfg(test)]
#[path = "named_tests.rs"]
mod tests;
