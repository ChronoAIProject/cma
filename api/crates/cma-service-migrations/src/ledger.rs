//! Durable migration claims and immutable receipts in a service-local collection.
use super::*;
use crate::claim_order::{
    check_claim_observation, check_completion_for_claim, claim_readback, plan_claim,
    ClaimObservation, ClaimStep,
};
use crate::ledger_rules::{
    check_active_checksum, completion_state, confirm_ledger_write, effect_was_dispatched,
    finish_lock_observation, followup_claim, fresh_claim, ledger_acknowledgement_steps,
    ledger_dispatch, ledger_lease_selector, ledger_receipt, migration_namespace_exists,
    plan_ledger_finish, plan_ledger_preflight, require_activation_receipt, require_completion_link,
    AcknowledgeLedger, ActiveLease, CompletionState, LedgerWrite, LockFields,
};

#[derive(Clone)]
pub(super) struct Lease {
    pub(super) manifest: Manifest,
    pub(super) attempt: String,
    pub(super) fence: i64,
}

impl Runner {
    fn unknown_history(&self) -> Document {
        let mut allowed = vec![
            doc! {"_id":"runner","schema":SCHEMA,"kind":"lock","service":self.service},
            doc! {"_id":"activation","schema":SCHEMA,"kind":"activation","service":self.service},
        ];
        for manifest in &self.manifests {
            allowed.push(doc!{"schema":SCHEMA,"service":self.service,"kind":{"$in":["attempt","completion","reconciliation"]},"migration":manifest.id,"checksum":manifest.checksum()});
        }
        doc! {"$nor":allowed}
    }
    // formal: core — Apply lock validation before reading strict and active receipts. | ledger_rules::plan_ledger_preflight
    pub(super) async fn preflight(&self) -> Result<()> {
        let history = self
            .rows
            .find_one(self.unknown_history())
            .max_time(IO)
            .await
            .map_err(database_error)?;
        check_claim_observation(ClaimObservation::UnknownHistoryPresent(history.is_some()))?;
        if let Some(lock) = self
            .rows
            .find_one(doc! {"_id":"runner"})
            .max_time(IO)
            .await
            .map_err(database_error)?
        {
            let plan = plan_ledger_preflight(LockFields {
                fence: lock.get_i64("fence").ok(),
                expires_at: lock.get_datetime("expires_at").ok(),
                holder: lock.get_str("holder").ok(),
                pending: lock.get_bool("pending").ok(),
                strict: lock.get_bool("strict").ok(),
                pending_checksum: lock.get_str("pending_checksum").ok(),
                pending_label: lock.get_str("pending_label").ok(),
                pending_command: lock.get_document("pending_command").ok(),
                active: lock.get_str("active").ok(),
            })?;
            if plan.check_activation {
                let receipt = self
                    .rows
                    .find_one(doc! {"_id":"activation","kind":"activation","service":self.service})
                    .max_time(IO)
                    .await
                    .map_err(database_error)?;
                require_activation_receipt(receipt.as_ref())?;
            }
            if let Some(active) = plan.active {
                let manifest = self.manifest(active)?;
                check_active_checksum(lock.get_str("checksum").ok(), &manifest.checksum())?;
            }
        }
        Ok(())
    }
    // formal: core — Read the driver error and tolerate only an existing namespace before seeding the lock. | ledger_rules::migration_namespace_exists
    pub(super) async fn initialize(&self) -> Result<()> {
        if let Err(error) = self.db.create_collection(self.rows.name()).await {
            let code = match error.kind.as_ref() {
                mongodb::error::ErrorKind::Command(command) => Some(command.code),
                _ => None,
            };
            if !migration_namespace_exists(code) {
                return Err(database_error(error));
            }
        }
        self.rows.update_one(doc!{"_id":"runner"},doc!{"$setOnInsert":{"schema":SCHEMA,"kind":"lock","service":self.service,"fence":0_i64,"holder":"","expires_at":DateTime::from_millis(0),"active":Bson::Null,"checksum":Bson::Null,"pending":false,"strict":false}})
            .upsert(true).await.map_err(database_error)?;
        self.preflight().await
    }
    pub async fn completed(&self, manifest: Manifest) -> Result<bool> {
        let id = format!("completed:{}", manifest.id);
        let observation = self
            .rows
            .find_one(doc! {"_id":&id})
            .max_time(IO)
            .await
            .map_err(database_error)?;
        let CompletionState::Inspect(row) = completion_state(observation) else {
            return Ok(false);
        };
        let (attempt, fence) =
            require_completion_link(completion_link(&row, manifest, self.service))?;
        let linked = self
            .rows
            .find_one(doc! {"_id":&attempt})
            .max_time(IO)
            .await
            .map_err(database_error)?;
        if !linked.is_some_and(|row| {
            completed_attempt_matches(&row, manifest, self.service, &attempt, fence)
        }) {
            return Err("migration completion receipt missing or invalid");
        }
        Ok(true)
    }
    pub(super) async fn claim(
        &self,
        manifest: Manifest,
        release: &Release<'_>,
        legacy: bool,
    ) -> Result<Lease> {
        let attempt = format!("attempt:{}", uuid::Uuid::new_v4().simple());
        self.claim_named(manifest, release, legacy, &attempt).await
    }
    // formal: core — Carry the original attempt identity with the fresh claim mode. | ledger_rules::fresh_claim
    pub(super) async fn claim_named(
        &self,
        manifest: Manifest,
        release: &Release<'_>,
        legacy: bool,
        attempt: &str,
    ) -> Result<Lease> {
        let claim = fresh_claim(legacy, attempt);
        self.claim_inner(
            manifest,
            release,
            claim.legacy,
            claim.attempt,
            claim.followup,
        )
        .await
    }

    // formal: core — Bind the new attempt to strict follow-up custody. | ledger_rules::followup_claim
    pub(super) async fn claim_followup(
        &self,
        manifest: Manifest,
        release: &Release<'_>,
    ) -> Result<Lease> {
        let attempt = format!("attempt:{}", uuid::Uuid::new_v4().simple());
        let claim = followup_claim(&attempt);
        self.claim_inner(
            manifest,
            release,
            claim.legacy,
            claim.attempt,
            claim.followup,
        )
        .await
    }

    // formal: blocked — MongoDB reads and sessions are outside Verus. plan_claim orders checks and writes; check_claim_observation and claim_readback qualify their inputs. | migration_followup_requires_a_completion_receipt
    async fn claim_inner(
        &self,
        manifest: Manifest,
        release: &Release<'_>,
        legacy: bool,
        attempt: &str,
        followup: bool,
    ) -> Result<Lease> {
        let plan = plan_claim(manifest.prerequisites, legacy, followup);
        for prerequisite in plan.prerequisites {
            let completed = self.completed(self.manifest(prerequisite)?).await?;
            check_claim_observation(ClaimObservation::PrerequisiteCompleted(completed))?;
        }
        let mut session = transaction::start(&self.db).await?;
        let result = async {
            let mut acquired = None;
            for step in plan.steps {
                match step {
                    ClaimStep::CheckHistory => {
                        let unknown = self.rows.find_one(self.unknown_history())
                            .session(&mut session).await.map_err(database_error)?;
                        check_claim_observation(ClaimObservation::UnknownHistoryPresent(unknown.is_some()))?;
                    }
                    ClaimStep::CheckCompletion(followup) => {
                        let completed = self.rows.find_one(doc!{"_id":format!("completed:{}",manifest.id)})
                            .session(&mut session).await.map_err(database_error)?.is_some();
                        check_completion_for_claim(completed, followup)?;
                    }
                    ClaimStep::AcquireLease(strict) => {
                        let filter = doc!{"_id":"runner","schema":SCHEMA,"service":self.service,"pending":false,"strict":strict,"$or":[{"active":Bson::Null},{"active":manifest.id,"checksum":manifest.checksum()}],"$expr":{"$lte":["$expires_at","$$NOW"]}};
                        let lock = self.rows.find_one_and_update(filter,
                            vec![doc!{"$set":{"active":manifest.id,"checksum":manifest.checksum(),"holder":attempt,"fence":{"$add":["$fence",1_i64]},"claimed_at":"$$NOW","expires_at":{"$add":["$$NOW",LEASE_MS]}}}])
                            .return_document(ReturnDocument::After).session(&mut session).await.map_err(database_error)?.ok_or("migration lease held or an interrupted effect requires reconciliation")?;
                        acquired = Some(claim_readback(
                            lock.get_i64("fence").ok(),
                            lock.get_datetime("claimed_at").ok().copied(),
                        )?);
                    }
                    ClaimStep::InterruptOlderAttempts => {
                        let (fence, _) = acquired.expect("claim plan acquires lease before writes");
                        // A new holder may resume attempts that stopped before their effect.
                        self.rows.update_many(doc!{"kind":"attempt","migration":manifest.id,"outcome":"running","fence":{"$lt":fence}},doc!{"$set":{"outcome":"interrupted"}}).session(&mut session).await.map_err(database_error)?;
                    }
                    ClaimStep::InsertAttempt { legacy } => {
                        let (fence, started) = acquired.expect("claim plan acquires lease before writes");
                        self.rows.insert_one(doc!{"_id":attempt,"schema":SCHEMA,"kind":"attempt","service":self.service,"migration":manifest.id,"checksum":manifest.checksum(),"source":release.source,"image":release.image,"fence":fence,"started_at":started,"outcome":"running","legacy":legacy,"effects":0_i64}).session(&mut session).await.map_err(database_error)?;
                    }
                }
            }
            let (fence, _) = acquired.expect("claim plan acquires lease before success");
            Ok::<_, &'static str>(Lease { manifest, attempt: attempt.to_owned(), fence })
        }.await;
        match result {
            Ok(lease) => {
                transaction::commit(session)
                    .await
                    .map_err(|_| "migration claim commit unavailable")?;
                Ok(lease)
            }
            Err(reason) => Err(transaction::abort_after(session, "claim", reason).await),
        }
    }
    // formal: core — Encode the checked service and lease identity as a MongoDB fence. | ledger_rules::ledger_lease_selector
    pub(super) fn lease_filter(&self, lease: &Lease) -> Document {
        let checksum = lease.manifest.checksum();
        let selector = ledger_lease_selector(
            self.service,
            ActiveLease {
                migration: lease.manifest.id,
                checksum: &checksum,
                holder: &lease.attempt,
                fence: lease.fence,
            },
        );
        doc! {"_id":"runner","schema":SCHEMA,"service":selector.service,"active":selector.migration,"checksum":selector.checksum,"holder":selector.holder,"fence":selector.fence,"$expr":{"$gt":["$expires_at","$$NOW"]}}
    }
    // formal: core — Renew the fenced row and check the driver's matched count. | ledger_rules::confirm_ledger_write
    pub(super) async fn renew(&self, lease: &Lease) -> Result<()> {
        let result = self
            .rows
            .update_one(
                self.lease_filter(lease),
                vec![doc! {"$set":{"expires_at":{"$add":["$$NOW",LEASE_MS]}}}],
            )
            .await
            .map_err(database_error)?;
        confirm_ledger_write(LedgerWrite::Renew, result.matched_count)
    }
    // formal: core — Write the planned dispatch and require one matched lease. | ledger_rules::ledger_dispatch
    pub(super) async fn begin_effect(
        &self,
        lease: &Lease,
        digest: &str,
        label: &str,
        command: &Document,
    ) -> Result<()> {
        let mut filter = self.lease_filter(lease);
        filter.insert("pending", false);
        let dispatch = ledger_dispatch(digest, label, command);
        let result=self.rows.update_one(filter,vec![doc!{"$set":{"pending":true,"pending_checksum":dispatch.digest,"pending_label":dispatch.label,"pending_command":{"$literal":dispatch.command},"dispatched_at":"$$NOW"}}]).await.map_err(database_error)?;
        confirm_ledger_write(LedgerWrite::Dispatch, result.matched_count)
    }
    // formal: core — Apply the two checked acknowledgement stages in a transaction. | ledger_rules::ledger_acknowledgement_steps
    pub(super) async fn end_effect(
        &self,
        lease: &Lease,
        digest: &str,
        outcome: &str,
    ) -> Result<()> {
        let mut session = transaction::start(&self.db).await?;
        let steps = ledger_acknowledgement_steps(&lease.attempt, lease.fence, digest, outcome);
        let result=async {
            for step in steps {
                match step {
                    AcknowledgeLedger::Clear { pending_checksum } => {
                        let mut filter = self.lease_filter(lease);
                        filter.insert("pending_checksum", pending_checksum);
                        filter.insert("pending", true);
                        let modified = self.rows.update_one(filter,doc!{"$set":{"pending":false,"pending_checksum":Bson::Null,"pending_label":Bson::Null,"pending_command":Bson::Null}})
                            .session(&mut session).await.map_err(database_error)?;
                        confirm_ledger_write(LedgerWrite::Acknowledge, modified.matched_count)?;
                    }
                    AcknowledgeLedger::Record { attempt, fence, digest, outcome } => {
                        let modified = self.rows.update_one(doc!{"_id":attempt,"fence":fence,"outcome":"running"},doc!{"$inc":{"effects":1_i64},"$set":{"last_effect":digest,"last_effect_outcome":outcome}})
                            .session(&mut session).await.map_err(database_error)?;
                        confirm_ledger_write(LedgerWrite::FinishAttempt, modified.matched_count)?;
                    }
                }
            }
            Ok(())
        }.await;
        match result {
            Ok(()) => transaction::commit(session).await,
            Err(reason) => {
                Err(transaction::abort_after(session, "acknowledge effect", reason).await)
            }
        }
    }
    // formal: core — Apply the checked lease release, attempt disposition and completion decision. | ledger_rules::plan_ledger_finish
    pub(super) async fn finish(
        &self,
        lease: &Lease,
        success: bool,
        preserve_completion: bool,
    ) -> Result<()> {
        let mut session = transaction::start(&self.db).await?;
        let plan = plan_ledger_finish(success, preserve_completion);
        let result=async {
            let mut set=doc!{"expires_at":DateTime::from_millis(0)};
            if plan.clear_holder {set.extend(doc!{"holder":"","active":Bson::Null,"checksum":Bson::Null,"pending":false,"pending_checksum":Bson::Null,"pending_label":Bson::Null,"pending_command":Bson::Null});}
            let mut filter=self.lease_filter(lease);if plan.require_idle{filter.insert("pending",false);}
            let observed = self.rows.find_one_and_update(filter,doc!{"$set":set}).session(&mut session).await.map_err(database_error)?;
            let lock = finish_lock_observation(observed)?;
            let modified=self.rows.update_one(doc!{"_id":&lease.attempt,"fence":lease.fence,"outcome":"running"},vec![doc!{"$set":{"outcome":plan.outcome,"finished_at":"$$NOW","effect_dispatched":effect_was_dispatched(lock.get_bool("pending").ok())}}]).session(&mut session).await.map_err(database_error)?;
            confirm_ledger_write(LedgerWrite::FinishAttempt, modified.matched_count)?;
            if plan.insert_completion {
                let checksum = lease.manifest.checksum();
                let receipt = ledger_receipt(self.service, ActiveLease {
                    migration: lease.manifest.id,
                    checksum: &checksum,
                    holder: &lease.attempt,
                    fence: lease.fence,
                });
                self.rows.insert_one(doc!{"_id":format!("completed:{}",receipt.migration),"schema":SCHEMA,"kind":"completion","service":receipt.service,"migration":receipt.migration,"checksum":receipt.checksum,"attempt":receipt.attempt,"fence":receipt.fence}).session(&mut session).await.map_err(database_error)?;
            }
            Ok(())
        }.await;
        match result {
            Ok(()) => transaction::commit(session).await,
            Err(reason) => Err(transaction::abort_after(session, "finish", reason).await),
        }
    }
    /// The ledger remains blocked while a previously dispatched effect is uncertain.
    /// A subsequent command can present a drained execution receipt through the
    /// service's operator cutover mechanism, never infer it from a lease timeout.
    pub async fn pending_effect(&self) -> Result<Option<Document>> {
        self.rows.find_one(doc!{"_id":"runner","pending":true}).projection(doc!{"_id":0,"active":1,"checksum":1,"fence":1,"holder":1,"dispatched_at":1,"pending_checksum":1,"pending_label":1,"pending_command":1}).max_time(IO).await.map_err(database_error)
    }
}
