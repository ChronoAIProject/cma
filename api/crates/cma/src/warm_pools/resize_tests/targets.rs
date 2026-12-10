use super::super::*;

/// Several durable targets with the Mongo store's id, plan and fence rules.
type FindGate = (
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<bool>,
);

#[derive(Default)]
pub(in crate::warm_pools::tests) struct Targets {
    pub(in crate::warm_pools::tests) rows: Mutex<Vec<PoolTarget>>,
    pub(in crate::warm_pools::tests) claims: Mutex<Vec<String>>,
    pub(in crate::warm_pools::tests) find_error: AtomicBool,
    pub(in crate::warm_pools::tests) claim_error: AtomicBool,
    pub(in crate::warm_pools::tests) list_error_after: std::sync::atomic::AtomicUsize,
    pub(in crate::warm_pools::tests) retirement_claim_error: AtomicBool,
    pub(in crate::warm_pools::tests) find_gate: Mutex<Option<FindGate>>,
    clock: std::sync::atomic::AtomicI64,
}

impl Targets {
    pub(in crate::warm_pools::tests) fn machine(&self, image: &str) -> Vec<PoolTarget> {
        let rows = self.rows.lock().unwrap();
        rows.iter()
            .filter(|row| row.machine && row.plan.spec.image.uri == image)
            .cloned()
            .collect()
    }

    /// Retirement zeroes the count and keeps the tombstone.
    pub(in crate::warm_pools::tests) fn retire(&self, id: &str) {
        let mut rows = self.rows.lock().unwrap();
        let row = rows.iter_mut().find(|row| row.id == id).unwrap();
        row.retiring = true;
        row.retired = true;
        row.target_replicas = 0;
        row.revision += 1;
    }
}

#[async_trait]
impl PoolTargetStore for Targets {
    async fn activate(&self, _: &str) -> Result<(), WarmPoolError> {
        Ok(())
    }
    async fn list(&self) -> Result<Vec<PoolTarget>, WarmPoolError> {
        if self
            .list_error_after
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| {
                remaining.checked_sub(1)
            })
            == Ok(1)
        {
            return Err(WarmPoolError::Unavailable);
        }
        tokio::task::yield_now().await;
        let rows = self.rows.lock().unwrap();
        Ok(rows.iter().filter(|row| !row.retired).cloned().collect())
    }
    async fn find(&self, id: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        let gate = self.find_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            entered.send(()).unwrap();
            if !matches!(release.await, Ok(true)) {
                return Err(WarmPoolError::Unavailable);
            }
        }
        let mut rows = self.rows.lock().unwrap();
        if let (true, Some(row)) = (
            self.find_error.swap(false, Ordering::SeqCst),
            rows.iter_mut().find(|row| row.id == id),
        ) {
            row.error = Some("unavailable".into());
        }
        Ok(rows.iter().find(|row| row.id == id).cloned())
    }
    async fn insert(&self, target: PoolTarget) -> Result<PoolTarget, WarmPoolError> {
        tokio::task::yield_now().await;
        let mut rows = self.rows.lock().unwrap();
        if let Some(existing) = rows.iter().find(|row| row.id == target.id) {
            return Ok(existing.clone());
        }
        if rows
            .iter()
            .any(|row| row.plan.config_sha256 == target.plan.config_sha256)
        {
            return Err(WarmPoolError::Conflict);
        }
        rows.push(target.clone());
        Ok(target)
    }
    async fn resize(
        &self,
        id: &str,
        body: &ResizeWarmPoolBody,
        operator_choice: bool,
    ) -> Result<PoolTarget, WarmPoolError> {
        let at = self.clock.fetch_add(1, Ordering::SeqCst) + 1;
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or(WarmPoolError::NotFound)?;
        if row.revision as u64 != body.expected_revision
            || row.retiring
            || row.retired
            || (operator_choice && !row.machine)
        {
            return Err(WarmPoolError::Conflict);
        }
        row.target_replicas = body.target_replicas;
        row.revision += 1;
        if operator_choice {
            row.operator_replicas = Some(OperatorReplicas {
                replicas: body.target_replicas,
                at: mongodb::bson::DateTime::from_millis(at),
            });
        }
        Ok(row.clone())
    }
    async fn request_reconcile(
        &self,
        id: &str,
        expected_revision: u64,
    ) -> Result<PoolTarget, WarmPoolError> {
        let now = mongodb::bson::DateTime::now();
        let now_ms = now.timestamp_millis();
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or(WarmPoolError::NotFound)?;
        if row.revision as u64 != expected_revision || row.retired || row.lease_until > now {
            return Err(WarmPoolError::Conflict);
        }
        row.reconcile_after = mongodb::bson::DateTime::from_millis(0);
        if let Some(failure) = row.reconciliation_failure.as_mut() {
            failure.retry_after_ms = now_ms;
        }
        Ok(row.clone())
    }
    async fn latest_machine_operator_replicas(
        &self,
    ) -> Result<Option<OperatorReplicas>, WarmPoolError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .filter(|row| row.machine)
            .filter_map(|row| row.operator_replicas)
            .max_by_key(|choice| choice.at))
    }
    async fn claim(&self) -> Result<Option<PoolTarget>, WarmPoolError> {
        Ok(None)
    }
    async fn claim_target(&self, id: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        self.claims.lock().unwrap().push(id.into());
        if self.claim_error.swap(false, Ordering::SeqCst) {
            return Err(WarmPoolError::Unavailable);
        }
        Ok(None)
    }
    async fn claim_retirement(&self, _: &str) -> Result<Option<PoolTarget>, WarmPoolError> {
        if self.retirement_claim_error.swap(false, Ordering::SeqCst) {
            return Err(WarmPoolError::Unavailable);
        }
        Ok(None)
    }
    async fn bind(&self, _: &PoolTarget, _: &NativePoolBinding) -> Result<(), WarmPoolError> {
        unreachable!("seeding never binds provider capacity")
    }
    async fn finish(&self, _: &PoolTarget, _: bool) -> Result<(), WarmPoolError> {
        unreachable!("seeding never reconciles provider capacity")
    }
}
