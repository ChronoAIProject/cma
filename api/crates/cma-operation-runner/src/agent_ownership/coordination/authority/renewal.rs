use super::Authority;
use crate::agent_ownership::coordination::{
    lease_operation::{LeaseWrite, WriteOutcome},
    OwnershipError, OwnershipLease, STORE_DEADLINE_MS,
};
use crate::ownership::{
    renewal_admission, renewal_receipt, RenewalAdmission, RenewalReceipt,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

impl Authority {
    pub(in crate::agent_ownership::coordination) async fn renew_store_owned(
        &self,
    ) -> Result<OwnershipLease, OwnershipError> {
        let operation = self.admit_renewal(|| self.start_store_renewal())?;
        self.await_renewal(
            operation,
            Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
        )
        .await
    }

    #[cfg(feature = "qualification-hooks")]
    pub(in crate::agent_ownership::coordination) async fn renew_store_qualified(
        &self,
        window: crate::agent_ownership::coordination::RenewalWindow,
        select: impl FnOnce() -> Option<crate::agent_ownership::coordination::qualification::RenewalAttempt>,
    ) -> Result<OwnershipLease, OwnershipError> {
        let mut waiter = None;
        let operation = self.admit_renewal(|| match select() {
            Some(attempt) => {
                waiter = Some(attempt.waiter);
                LeaseWrite::renewal_with(async move { attempt.write.await.map(Some) })
            }
            None => self.start_store_renewal(),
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
        let until = Instant::now() + crate::agent_ownership::coordination::lease_operation::OPERATION_LIMIT;
        let result = self.await_renewal(operation, until).await;
        waiter.deliver(result, window, &self.token).await
    }

    // formal: blocked — The mutex and retained Tokio task provide the observation and execute the renewal plan. | challenged_renewal_replaces_a_valid_write_and_refuses_revoked_authority
    fn admit_renewal(
        &self,
        start: impl FnOnce() -> Arc<LeaseWrite>,
    ) -> Result<Arc<LeaseWrite>, OwnershipError> {
        let mut retained = self.renewal.lock().unwrap();
        let current = self.is_current();
        let observation = retained.as_ref().filter(|_| current).map(|operation| {
            matches!(operation.completed(), Some(WriteOutcome::Renewed(ref lease)) if self.validate_renewal(lease).is_ok())
        });
        match renewal_admission(current, observation) {
            RenewalAdmission::Refuse => return Err(OwnershipError::Stale),
            RenewalAdmission::Replace => {
                retained.take();
            }
            RenewalAdmission::Start | RenewalAdmission::Reuse => (),
        }
        Ok(retained.get_or_insert_with(start).clone())
    }

    pub(in crate::agent_ownership::coordination) async fn renew_challenged_owner(
        &self,
        renewal: super::super::ChallengeRenewal,
        until: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        let operation = self.admit_renewal(|| LeaseWrite::renewal_with(renewal))?;
        self.await_renewal(operation, until).await
    }

    fn start_store_renewal(&self) -> Arc<LeaseWrite> {
        LeaseWrite::renewal(
            self.store.as_ref().expect("store-backed authority").clone(),
            self.token.clone(),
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

    pub(in crate::agent_ownership::coordination) async fn join_renewal_until(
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
            WriteOutcome::Uncertain(error @ OwnershipError::Unavailable(_)) => {
                // The write task has finished. A lost reply must fence a live lease,
                // but cannot pin local custody past store-confirmed expiry. The
                // subsequent release still matches the exact owner and epoch.
                let Some(store) = self.store.as_ref() else {
                    return Err(error);
                };
                match tokio::time::timeout_at(until, store.owner(&self.token.agent_id)).await {
                    Ok(Ok(None)) => Ok(()),
                    Ok(Err(reason)) => Err(reason),
                    Ok(Ok(Some(_))) | Err(_) => Err(error),
                }
            }
            WriteOutcome::RenewalRefused(error) | WriteOutcome::Uncertain(error) => Err(error),
            WriteOutcome::Acquired { .. } | WriteOutcome::ReconciledAcquisition(_) => Err(
                OwnershipError::Invalid("renewal returned another operation".into()),
            ),
        }
    }

    pub(in crate::agent_ownership::coordination) async fn abort_renewal_until(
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

    // formal: blocked — Project the legacy token and allocate the existing error text. | challenged_renewal_preserves_the_error_and_retains_the_rejected_write
    fn validate_renewal(&self, lease: &OwnershipLease) -> Result<(), OwnershipError> {
        match renewal_receipt(
            self.token.identity(),
            lease.token.identity(),
            lease.expires_at_ms,
        ) {
            RenewalReceipt::WrongOwner => Err(OwnershipError::Invalid(
                "renewal returned a different ownership token".into(),
            )),
            RenewalReceipt::InvalidDeadline => Err(OwnershipError::Invalid(
                "renewal returned an invalid deadline".into(),
            )),
            RenewalReceipt::Accepted => Ok(()),
        }
    }
}
