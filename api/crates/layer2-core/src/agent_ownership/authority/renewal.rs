use super::Authority;
use crate::agent_ownership::{
    lease_operation::{LeaseWrite, WriteOutcome},
    OwnershipError, OwnershipLease, STORE_DEADLINE_MS,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

impl Authority {
    pub(in crate::agent_ownership) async fn renew_store_owned(
        &self,
        cutoff: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        let (operation, _) = self.admit_renewal(|| self.start_store_renewal(cutoff))?;
        self.await_renewal(
            operation,
            Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
        )
        .await
    }

    pub(in crate::agent_ownership) async fn renew_store_owned_for_challenge(
        &self,
        received_at: Instant,
        cutoff: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        let store = self.store.as_ref().expect("store-backed authority");
        loop {
            if Instant::now() >= cutoff {
                return Err(crate::agent_ownership::lease_operation::unresolved());
            }
            let (operation, started) = self.admit_renewal(|| {
                let store = store.clone();
                let token = self.token.clone();
                LeaseWrite::renewal_with(async move {
                    store
                        .renew_challenge_until(&token, received_at, cutoff)
                        .await
                })
            })?;
            let lease = self.await_renewal(operation, cutoff).await?;
            if started {
                return Ok(lease);
            }
            // A pre-existing operation may predate this challenge. Wait for
            // it to settle, then enqueue a fresh renewal for this challenge.
        }
    }

    #[cfg(feature = "qualification-hooks")]
    pub(in crate::agent_ownership) async fn renew_store_qualified(
        &self,
        window: crate::agent_ownership::RenewalWindow,
        cutoff: Instant,
        select: impl FnOnce() -> Option<crate::qualification::RenewalAttempt>,
    ) -> Result<OwnershipLease, OwnershipError> {
        let mut waiter = None;
        let (operation, _) = self.admit_renewal(|| match select() {
            Some(attempt) => {
                waiter = Some(attempt.waiter);
                LeaseWrite::renewal_with(attempt.write)
            }
            None => self.start_store_renewal(cutoff),
        })?;
        let Some(waiter) = waiter else {
            return self
                .await_renewal(
                    operation,
                    Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
                )
                .await;
        };
        // The coordinator supplies the caller deadline. Keep the store task
        // available for settlement after that caller stops waiting.
        let until = Instant::now() + crate::agent_ownership::lease_operation::OPERATION_LIMIT;
        let result = self.await_renewal(operation, until).await;
        waiter.deliver(result, window, &self.token).await
    }

    fn admit_renewal(
        &self,
        start: impl FnOnce() -> Arc<LeaseWrite>,
    ) -> Result<(Arc<LeaseWrite>, bool), OwnershipError> {
        let mut retained = self.renewal.lock().unwrap();
        if !self.is_current() {
            return Err(OwnershipError::Stale);
        }
        if retained.as_ref().is_some_and(|operation| matches!(operation.completed(), Some(WriteOutcome::Renewed(ref lease)) if self.validate_renewal(lease).is_ok())) {
            retained.take();
        }
        let started = retained.is_none();
        Ok((retained.get_or_insert_with(start).clone(), started))
    }

    fn start_store_renewal(&self, cutoff: Instant) -> Arc<LeaseWrite> {
        LeaseWrite::renewal(
            self.store.as_ref().expect("store-backed authority").clone(),
            self.token.clone(),
            cutoff,
        )
    }

    async fn await_renewal(
        &self,
        operation: Arc<LeaseWrite>,
        until: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        match operation.join_until(until).await? {
            WriteOutcome::Renewed(lease) => {
                self.validate_renewal(&lease)?;
                Ok(lease)
            }
            WriteOutcome::RenewalRefused(error)
            | WriteOutcome::Uncertain(error)
            | WriteOutcome::NotIssued(error) => Err(error),
            WriteOutcome::Acquired { .. } | WriteOutcome::ReconciledAcquisition(_) => Err(
                OwnershipError::Invalid("renewal returned another operation".into()),
            ),
        }
    }

    pub(in crate::agent_ownership) async fn join_renewal_until(
        &self,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        let operation = self.renewal.lock().unwrap().clone();
        let Some(operation) = operation else {
            return Ok(());
        };
        match operation.join_until(until).await? {
            WriteOutcome::Renewed(lease) => self.validate_renewal(&lease),
            // This is termination of the store operation, not authority or
            // receiver settlement. The ordinary caller still receives Stale.
            WriteOutcome::RenewalRefused(OwnershipError::Stale) | WriteOutcome::NotIssued(_) => {
                Ok(())
            }
            WriteOutcome::RenewalRefused(error) | WriteOutcome::Uncertain(error) => Err(error),
            WriteOutcome::Acquired { .. } | WriteOutcome::ReconciledAcquisition(_) => Err(
                OwnershipError::Invalid("renewal returned another operation".into()),
            ),
        }
    }

    pub(in crate::agent_ownership) async fn abort_renewal_until(
        &self,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        let operation: Option<Arc<LeaseWrite>> = self.renewal.lock().unwrap().clone();
        if let Some(operation) = operation {
            operation.abort_until(until).await?;
            match operation.completed() {
                Some(WriteOutcome::Renewed(lease)) => self.validate_renewal(&lease)?,
                Some(WriteOutcome::RenewalRefused(error) | WriteOutcome::Uncertain(error))
                    if !matches!(
                        error,
                        OwnershipError::Unavailable(_) | OwnershipError::Stale
                    ) =>
                {
                    return Err(error)
                }
                _ => (),
            }
        }
        Ok(())
    }

    fn validate_renewal(&self, lease: &OwnershipLease) -> Result<(), OwnershipError> {
        if lease.token != self.token {
            return Err(OwnershipError::Invalid(
                "renewal returned a different ownership token".into(),
            ));
        }
        if lease.expires_at_ms <= 0 {
            return Err(OwnershipError::Invalid(
                "renewal returned an invalid deadline".into(),
            ));
        }
        Ok(())
    }
}
