//! Operator-initiated warm pool commands (list, configure, resize, reconcile).
use super::*;
use layer1_public::rest::admin::warm_pools::ReconcileWarmPoolBody;

#[async_trait]
impl WarmPoolAdministration for NativeWarmPools {
    async fn list(&self, caller: &Caller) -> Result<WarmPoolList, WarmPoolError> {
        authorize(caller)?;
        self.inventory().await
    }

    async fn configure(
        &self,
        caller: &Caller,
        key: &str,
        body: ConfigureWarmPoolBody,
    ) -> Result<WarmPoolView, WarmPoolError> {
        authorize(caller)?;
        if key.is_empty()
            || key.len() > 128
            || !key.bytes().all(|byte| byte.is_ascii_graphic())
            || body.target_replicas > 1000
            || !(1..=1_048_576).contains(&body.cpu_millis)
            || !(1..=1_048_576).contains(&body.memory_mib)
        {
            return Err(WarmPoolError::Invalid);
        }
        let id = target_id(&caller.subject.0, key);
        if let Some(existing) = self.store.find(&id).await? {
            return replay(existing, &body).map(|target| target.view(None, true));
        }
        if self.default_holds.lane(false) {
            return Err(WarmPoolError::Conflict);
        }
        let provider = self
            .adapter
            .native_pools()
            .ok_or(WarmPoolError::Unavailable)?;
        let plan = provider
            .plan(&NativePoolSpec {
                cold_canary: false,
                image: self.released_images().agent,
                cpu_millis: body.cpu_millis,
                memory_mib: body.memory_mib,
                home: self.home.clone().ok_or(WarmPoolError::Unavailable)?,
            })
            .map_err(|_| WarmPoolError::Invalid)?;
        let target = PoolTarget {
            id,
            activated_at: None,
            agent_plan_activated_at: None,
            machine_plan_activated_at: None,
            machine: false,
            retiring: false,
            retired: false,
            document_schema_version: 1,
            revision: 1,
            actor: caller.subject.0.clone(),
            target_replicas: body.target_replicas,
            requested: body.clone(),
            plan,
            binding: None,
            applied_revision: 0,
            operator_resize: None,
            error: None,
            reconciliation_failure: None,
            lease: None,
            lease_until: mongodb::bson::DateTime::from_millis(0),
            reconcile_after: mongodb::bson::DateTime::from_millis(0),
            operator_replicas: None,
        };
        let target = replay(self.insert_target(target).await?, &body)?;
        Ok(target.view(None, true))
    }

    async fn resize(
        &self,
        caller: &Caller,
        id: &str,
        body: ResizeWarmPoolBody,
    ) -> Result<WarmPoolView, WarmPoolError> {
        authorize(caller)?;
        if body.target_replicas > 1000
            || body.expected_revision == 0
            || body.expected_revision >= i64::MAX as u64
        {
            return Err(WarmPoolError::Invalid);
        }
        // Only a resize of the current machine plan is the operator's desired
        // machine count; zeroing superseded capacity merely drains it.
        let target = self.store.find(id).await?.ok_or(WarmPoolError::NotFound)?;
        if self.default_holds.lane(target.machine) {
            return Err(WarmPoolError::Conflict);
        }
        let operator_choice = if body.target_replicas > 0 {
            if !self.current_plan(&target)? {
                return Err(WarmPoolError::Conflict);
            }
            target.machine
        } else {
            target.machine && matches!(self.current_plan(&target), Ok(true))
        };
        let target = self.store.resize(id, &body, operator_choice).await?;
        Ok(target.view(None, true))
    }

    async fn reconcile(
        &self,
        caller: &Caller,
        id: &str,
        body: ReconcileWarmPoolBody,
    ) -> Result<WarmPoolView, WarmPoolError> {
        authorize(caller)?;
        if body.expected_revision == 0 || body.expected_revision >= i64::MAX as u64 {
            return Err(WarmPoolError::Invalid);
        }
        let target = self.store.find(id).await?.ok_or(WarmPoolError::NotFound)?;
        if self.default_holds.lane(target.machine) {
            return Err(WarmPoolError::Conflict);
        }
        let target = self
            .store
            .request_reconcile(id, body.expected_revision)
            .await?;
        Ok(target.view(None, true))
    }
}
