use super::*;

#[async_trait]
impl PoolTargetStore for MongoNativeWarmPools {
    async fn begin_candidate_effect(&self, target: &PoolTarget) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        self.authorize_candidate_effect(target).await
    }

    async fn candidate_pending(&self, target: &PoolTarget) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = fence(target);
        filter.insert("preparation.pending_revision", doc! {"$type": "long"});
        Ok(self
            .targets
            .find_one(filter)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .is_some())
    }

    async fn confirm_candidate_barrier(&self, target: &PoolTarget) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = fence(target);
        filter.insert("preparation.pending_revision", doc! {"$type": "long"});
        self.check_fenced_write(self.targets.update_one(filter, doc! {
            "$set": {"retiring": true, "target_replicas": 0_i64, "lease": mongodb::bson::Bson::Null,
                "lease_until": DateTime::from_millis(0), "reconcile_after": DateTime::from_millis(0)},
            "$inc": {"revision": 1_i64}, "$unset": {"preparation.pending_revision": ""},
        }).await).await
    }
    async fn candidate_protected(&self, target: &PoolTarget) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = self.scope();
        filter.extend(doc! {"_id": &target.id, "preparation": {"$exists": true}});
        Ok(self
            .targets
            .find_one(filter)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .is_some())
    }
    async fn activate(&self, id: &str) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        retirement::activate(self, id).await
    }
    async fn corrupt_default_target(
        &self,
        plan: &NativePoolConfiguration,
    ) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = self.scope();
        filter.insert("plan.config_sha256", &plan.config_sha256);
        self.held_plan(filter).await
    }

    async fn default_pin_conflicts(
        &self,
        plan: &NativePoolConfiguration,
        machine: bool,
    ) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        let mut scope = self.scope();
        scope.insert("plan.config_sha256", &plan.config_sha256);
        if self.held_plan(scope.clone()).await? {
            return Ok(true);
        }
        let exact = self
            .targets
            .find_one(scope)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        if let Some(exact) = exact.map(validate).transpose()? {
            if exact.machine != machine || exact.retiring || exact.retired {
                return Ok(true);
            }
            if exact.activated_at.is_some() {
                let mut scope = retirement::release_scope(self, machine);
                scope.insert("activated_at", doc! {"$type": "date"});
                let latest = self
                    .targets
                    .find_one(scope)
                    .sort(retirement::release_order(machine))
                    .await
                    .map_err(|_| WarmPoolError::Unavailable)?;
                if let Some(row) = latest {
                    let superseded = if machine {
                        row.machine_plan_activated_at.is_some()
                            && (row.id != exact.id
                                || retirement::machine_selection_ambiguous(self, &row).await?)
                    } else {
                        row.agent_plan_activated_at.is_some()
                            && (row.id != exact.id
                                || retirement::agent_selection_ambiguous(self, &row).await?)
                    };
                    if superseded {
                        return Ok(true);
                    }
                }
            }
        }
        match self.verify_bootstrap(machine, &plan.spec.image.uri).await {
            Ok(()) => Ok(false),
            Err(WarmPoolError::Conflict) => Ok(true),
            Err(error) => Err(error),
        }
    }
    #[cfg(test)]
    async fn retirement_homes(
        &self,
        target: &PoolTarget,
        image: &str,
    ) -> Result<Option<Vec<layer3_adapter::HomeVolumeAttachment>>, WarmPoolError> {
        self.check_startup_schema()?;
        let durable = self.current_retirement_image(target, image).await?;
        retirement::homes(self, target, &durable).await
    }
    async fn scan_retirement_drain(
        &self,
        target: &PoolTarget,
        image: &str,
    ) -> Result<RetirementScan, WarmPoolError> {
        self.check_startup_schema()?;
        let durable = self.current_retirement_image(target, image).await?;
        retirement::drain_homes(self, target, &durable).await
    }
    async fn defer_quarantined_retirement(&self, target: &PoolTarget) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.check_fenced_write(self.targets.update_one(fence(target), doc! {
            "$set": {
                "lease": mongodb::bson::Bson::Null,
                "lease_until": DateTime::from_millis(0),
                "reconcile_after": DateTime::from_millis(DateTime::now().timestamp_millis() + 15_000),
            }
        }).await).await
    }
    async fn begin_retirement(&self, target: &PoolTarget) -> Result<PoolTarget, WarmPoolError> {
        self.check_startup_schema()?;
        retirement::begin(self, target).await
    }
    async fn remove_retired(&self, target: &PoolTarget) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        retirement::remove(self, target).await
    }
    async fn list(&self) -> Result<Vec<PoolTarget>, WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = self.scope();
        filter.insert("retired", doc! {"$ne":true});
        if self.startup_document_containment {
            let rows: Vec<_> = self
                .targets
                .clone_with_type::<Document>()
                .find(filter)
                .sort(doc! {"_id":1})
                .limit(MAX_TARGETS + 1)
                .await
                .map_err(|_| WarmPoolError::Unavailable)?
                .try_collect()
                .await
                .map_err(|_| WarmPoolError::Unavailable)?;
            if rows.len() > MAX_TARGETS as usize {
                return Err(WarmPoolError::Unavailable);
            }
            return Ok(rows
                .iter()
                .filter_map(|row| match decode_target(row) {
                    Ok(target) => Some(target),
                    Err(_) => {
                        crate::store::schema::log_held_document(COLLECTION, row.get("_id"));
                        None
                    }
                })
                .collect());
        }
        let rows: Vec<_> = self
            .targets
            .find(filter)
            .sort(doc! {"_id":1})
            .limit(MAX_TARGETS + 1)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .try_collect()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        if rows.len() > MAX_TARGETS as usize {
            return Err(WarmPoolError::Unavailable);
        }
        rows.into_iter().map(validate).collect()
    }

    async fn find(&self, id: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = self.scope();
        filter.insert("_id", id);
        self.targets
            .find_one(filter)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .map(validate)
            .transpose()
    }

    async fn insert(&self, target: PoolTarget) -> Result<PoolTarget, WarmPoolError> {
        self.check_startup_schema()?;
        self.insert_target(target, false).await
    }

    async fn insert_with_create_fence(
        &self,
        target: PoolTarget,
    ) -> Result<PoolTarget, WarmPoolError> {
        self.check_startup_schema()?;
        self.insert_target(target, true).await
    }

    async fn authorize_provider_create(&self, target: &PoolTarget) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        let mut filter = fence(target);
        filter.extend(doc! {"retiring": {"$ne": true}, "binding": mongodb::bson::Bson::Null});
        self.check_fenced_write(
            self.targets
                .update_one(
                    filter,
                    doc! {"$set": {"provider_create_never_dispatched": false}},
                )
                .await,
        )
        .await
    }

    async fn prepare_fixed_pool(
        &self,
        active: &PoolTarget,
        target: Option<PoolTarget>,
        generation: i64,
    ) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.record_fixed_preparation(active, target, generation)
            .await
    }
    async fn activate_fixed_pools(
        &self,
        targets: &[PoolTarget],
        provider: &dyn layer3_adapter::agent_sandbox::NativePoolControl,
        target_fencing: bool,
        generation: i64,
    ) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.select_fixed_preparations(targets, provider, target_fencing, generation)
            .await
    }
    async fn fixed_preparation(&self, target: &PoolTarget) -> Result<Option<bool>, WarmPoolError> {
        self.check_startup_schema()?;
        self.read_fixed_preparation(target).await
    }
    async fn begin_fixed_preparation(
        &self,
        target: &PoolTarget,
        active: &PoolTarget,
        generation: i64,
    ) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        self.authorize_fixed_effect(target, active, generation)
            .await
    }
    async fn withdraw_fixed_preparation(&self, target: &PoolTarget) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.clear_withdrawn_fixed_preparation(target).await
    }
    async fn pool_creates_fenced(&self, epoch: uuid::Uuid) -> Result<bool, WarmPoolError> {
        self.check_startup_schema()?;
        self.create_cutover_is_current(epoch).await
    }
    async fn remove_unbound_retired(
        &self,
        target: &PoolTarget,
        epoch: uuid::Uuid,
    ) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.retire_after_create_cutover(target, epoch).await
    }
    async fn resize(
        &self,
        id: &str,
        body: &ResizeWarmPoolBody,
        operator_choice: bool,
    ) -> Result<PoolTarget, WarmPoolError> {
        self.check_startup_schema()?;
        self.resize_target(id, body, operator_choice).await
    }

    async fn request_reconcile(
        &self,
        id: &str,
        expected_revision: u64,
    ) -> Result<PoolTarget, WarmPoolError> {
        self.check_startup_schema()?;
        self.request_reconcile_target(id, expected_revision).await
    }

    async fn latest_machine_operator_replicas(
        &self,
    ) -> Result<Option<OperatorReplicas>, WarmPoolError> {
        self.check_startup_schema()?;
        // Retired tombstones keep the decision; the scope does not exclude them.
        let mut filter = self.scope();
        filter.extend(doc! {"machine":true,"operator_replicas.at":{"$type":"date"}});
        Ok(self
            .targets
            .find_one(filter)
            .sort(doc! {"operator_replicas.at":-1,"_id":1})
            .await
            .map_err(|_| WarmPoolError::Unavailable)?
            .map(validate)
            .transpose()?
            .and_then(|target| target.operator_replicas))
    }

    async fn claim(&self) -> Result<Option<PoolTarget>, WarmPoolError> {
        self.check_startup_schema()?;
        self.claim_matching(None, true).await
    }

    async fn claim_target(&self, id: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        self.check_startup_schema()?;
        self.claim_matching(Some(id), false).await
    }

    async fn claim_retirement(&self, id: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        self.check_startup_schema()?;
        self.claim_matching(Some(id), true).await
    }

    async fn bind(
        &self,
        target: &PoolTarget,
        binding: &NativePoolBinding,
    ) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.bind_target(target, binding).await
    }

    async fn finish(&self, target: &PoolTarget, success: bool) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        let failure = (!success).then_some(PoolFailure::apply(
            "unavailable",
            "The native warm pool could not reconcile. Check provider availability and the recorded pool binding. Reconciliation retries automatically.",
        ));
        self.finish_attempt(target, failure).await
    }
    async fn finish_with_failure(
        &self,
        target: &PoolTarget,
        failure: PoolFailure,
    ) -> Result<(), WarmPoolError> {
        self.check_startup_schema()?;
        self.finish_attempt(target, Some(failure)).await
    }
}
