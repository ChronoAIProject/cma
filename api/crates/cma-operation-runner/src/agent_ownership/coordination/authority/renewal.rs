use super::Authority;
use crate::agent_ownership::coordination::{
    lease_operation::LeaseWrite, OwnershipError, OwnershipLease, STORE_DEADLINE_MS,
};
use crate::agent_ownership::renewal_settlement::{
    renewal_abort, renewal_join, renewal_readback, renewal_reply, RenewalJoin, RenewalReply,
};
use crate::ownership::{renewal_admission, renewal_receipt, RenewalAdmission, RenewalReceipt};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

impl Authority {
    // formal: core — Admit the retained write and wait for its proved renewal reply at the sampled store deadline. | agent_ownership::renewal_settlement::renewal_reply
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

    // formal: core — Use the qualification port's optional attempt and deliver the proved reply to its retained waiter. | agent_ownership::renewal_settlement::renewal_reply
    #[cfg(feature = "qualification-hooks")]
    pub(in crate::agent_ownership::coordination) async fn renew_store_qualified(
        &self,
        window: crate::agent_ownership::coordination::RenewalWindow,
        select: impl FnOnce() -> Option<
            crate::agent_ownership::coordination::qualification::RenewalAttempt,
        >,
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
        let until =
            Instant::now() + crate::agent_ownership::coordination::lease_operation::OPERATION_LIMIT;
        let result = self.await_renewal(operation, until).await;
        waiter.deliver(result, window, &self.token).await
    }

    // formal: core — Sample current custody and the retained task under the slot lock, then apply the checked admission and exact renewal receipt. | ownership::renewal_admission
    fn admit_renewal(
        &self,
        start: impl FnOnce() -> Arc<LeaseWrite>,
    ) -> Result<Arc<LeaseWrite>, OwnershipError> {
        let mut retained = self.renewal.lock().unwrap();
        let current = self.is_current();
        let observation = retained.as_ref().filter(|_| current).map(|operation| {
            operation
                .completed()
                .is_some_and(|outcome| match renewal_reply(outcome) {
                    RenewalReply::Validate(lease) => self.validate_renewal(&lease).is_ok(),
                    RenewalReply::Failed(_) | RenewalReply::WrongOperation => false,
                })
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

    // formal: core — Admit the supplied challenge task and await the checked result at the caller's deadline. | agent_ownership::renewal_settlement::renewal_reply
    pub(in crate::agent_ownership::coordination) async fn renew_challenged_owner(
        &self,
        renewal: super::super::ChallengeRenewal,
        until: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        let operation = self.admit_renewal(|| LeaseWrite::renewal_with(renewal))?;
        self.await_renewal(operation, until).await
    }

    // formal: no decision — Start the retained store renewal for the exact authority token.
    fn start_store_renewal(&self) -> Arc<LeaseWrite> {
        LeaseWrite::renewal(
            self.store.as_ref().expect("store-backed authority").clone(),
            self.token.clone(),
        )
    }

    // formal: core — Observe the retained task and apply the checked renewal reply. | agent_ownership::renewal_settlement::renewal_reply
    async fn await_renewal(
        &self,
        operation: Arc<LeaseWrite>,
        until: Instant,
    ) -> Result<OwnershipLease, OwnershipError> {
        self.apply_renewal_reply(renewal_reply(operation.join_until(until).await?))
    }

    // formal: core — Apply the checked join plan and make the owner read only when it requests one. | agent_ownership::renewal_settlement::renewal_join
    pub(in crate::agent_ownership::coordination) async fn join_renewal_until(
        &self,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        let operation = {
            let retained = self.renewal.lock().unwrap();
            Option::clone(&*retained)
        };
        let Some(operation) = operation else {
            return Ok(());
        };
        match renewal_join(operation.join_until(until).await?) {
            RenewalJoin::Settled => Ok(()),
            RenewalJoin::Reply(reply) => self.apply_renewal_reply(reply).map(|_| ()),
            RenewalJoin::ReadOwner(error) => {
                let readback = match self.store.as_ref() {
                    Some(store) => {
                        tokio::time::timeout_at(until, store.owner(&self.token.agent_id))
                            .await
                            .ok()
                    }
                    None => None,
                };
                renewal_readback(error, readback)
            }
        }
    }

    // formal: core — Abort the retained task before reading its final receipt and applying the checked abort rule. | agent_ownership::renewal_settlement::renewal_abort
    pub(in crate::agent_ownership::coordination) async fn abort_renewal_until(
        &self,
        until: Instant,
    ) -> Result<(), OwnershipError> {
        let operation = {
            let retained = self.renewal.lock().unwrap();
            Option::clone(&*retained)
        };
        if let Some(operation) = operation {
            operation.abort_until(until).await?;
            if let Some(lease) = renewal_abort(operation.completed())? {
                self.validate_renewal(&lease)?;
            }
        }
        Ok(())
    }

    // formal: core — Apply renewal_receipt to the selected lease and render the exact legacy error for the other-operation plan. | ownership::renewal_receipt
    fn apply_renewal_reply(
        &self,
        reply: RenewalReply<OwnershipLease>,
    ) -> Result<OwnershipLease, OwnershipError> {
        match reply {
            RenewalReply::Validate(lease) => {
                self.validate_renewal(&lease)?;
                Ok(lease)
            }
            RenewalReply::Failed(error) => Err(error),
            RenewalReply::WrongOperation => Err(OwnershipError::Invalid(
                "renewal returned another operation".into(),
            )),
        }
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
