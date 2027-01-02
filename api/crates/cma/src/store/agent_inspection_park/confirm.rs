//! Transfer a recovered operation back to ordinary exact-claim effect recovery.
use super::*;
use crate::store::sandbox_mongo::transient_retry_delay;
use layer2_core::agent_ownership::execution_owner;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::Timestamp;

pub(in crate::store) async fn confirm(
    store: &MongoSandboxStore,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
) -> Result<(), SandboxStoreError> {
    if !store.agent_inspection_parking || store.agent_ownership.is_none() {
        return Ok(());
    }
    let token = execution_owner()
        .filter(|token| token.agent_id == claimed.id && token.instance_id == lease.owner_member)
        .ok_or(SandboxStoreError::Conflict)?;
    let origin = lease.originating_fence();
    if lease.op_id.is_empty() || origin == 0 || origin > lease.op_fence {
        return Err(SandboxStoreError::Conflict);
    }
    let number = |value, name| signed(value, name).map_err(SandboxStoreError::Corrupt);
    let revision = number(claimed.revision, "inspection revision")?;
    let epoch = number(token.epoch, "inspection owner epoch")?;
    let fence = number(lease.op_fence, "inspection operation fence")?;
    let originating_fence = number(origin, "inspection originating fence")?;
    let mut live = vec![doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}];
    // Stop and Delete retain cleanup custody beyond their original deadline.
    if !matches!(
        lease.op_kind,
        MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
    ) {
        live.push(doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]});
    }
    // The proof is written with this exact claim. An older read cannot say
    // whether this claim consumed a retry, even if ownership still matches.
    let mut exact = doc! {
        "_id": claimed.id.as_str(), "revision": revision, "record.revision": revision,
        "owner": claimed.owner.as_str(), "record.sandbox_id": claimed.sandbox_id.as_str(),
        "agent_manager_work_epoch": epoch,
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": mongodb::bson::serialize_to_bson(&lease.op_kind).map_err(unavailable)?,
        "op_lease.op_fence": fence,
        "op_lease.admitted_fence": (origin != lease.op_fence).then_some(originating_fence),
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase).map_err(unavailable)?,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "$expr": {"$and": live},
    };
    let row = store
        .agents
        .find_one(exact.clone())
        .projection(doc! {FIELD: 1, CLAIM_PROOF: 1})
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    if matches!(row.get(CLAIM_PROOF), Some(Bson::Null)) {
        return Ok(());
    }
    let proof = row
        .get_document(CLAIM_PROOF)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let marker = row
        .get_document(FIELD)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let park_id = proof
        .get_str("id")
        .map_err(|_| SandboxStoreError::Conflict)?;
    let data = proof
        .get_document("binding")
        .map_err(|_| SandboxStoreError::Conflict)?;
    let parked_binding: RuntimeBinding =
        mongodb::bson::deserialize_from_document(data.clone()).map_err(unavailable)?;
    if &parked_binding != binding
        || marker.get_str("id").ok() != Some(park_id)
        || marker.get_document("binding").ok() != Some(data)
        || marker.get_bool("retry_claimed").ok() != Some(true)
        || marker.get_str("operation").ok() != Some(lease.op_id.as_str())
        || marker.get_i64("fence").ok() != Some(fence)
        || marker.get_i64("originating_fence").ok() != Some(originating_fence)
    {
        return Err(SandboxStoreError::Conflict);
    }
    if marker.get_bool("inspection_confirmed").unwrap_or(false) {
        return Ok(());
    }
    exact.insert(CLAIM_PROOF, proof.clone());
    exact.insert(FIELD, marker.clone());
    let parent = doc! {"_id": claimed.sandbox_id.as_str(), "owner": claimed.owner.as_str(),
    "record.runtime": data.clone()};
    let mut driver = MongoConfirmDriver {
        store,
        claimed,
        parent,
        exact,
    };
    bounded(run_confirm(&mut driver)).await.map_err(unavailable)
}

trait ConfirmTransactionDriver {
    type Session;
    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error>;
    async fn apply(&mut self, session: &mut Self::Session) -> Result<bool, FenceError>;
    async fn abort(&mut self, session: &mut Self::Session) -> Result<(), OwnershipError>;
    async fn commit(&mut self, session: &mut Self::Session) -> (CommitOutcome, Option<Timestamp>);
    async fn reconcile_unknown(
        &mut self,
        operation_time: Option<Timestamp>,
    ) -> Result<Option<()>, OwnershipError>;
}

struct MongoConfirmDriver<'a> {
    store: &'a MongoSandboxStore,
    claimed: &'a Agent,
    parent: Document,
    exact: Document,
}

impl ConfirmTransactionDriver for MongoConfirmDriver<'_> {
    type Session = (
        crate::store::transaction_terminal::GuardedSession,
        Option<crate::store::transaction_terminal::AdmittedTransaction>,
    );

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let member = self.store.admitted_owner_member(&self.claimed.id);
        let (mut session, admission) = self
            .store
            .open_admitted_session(member.as_deref(), store_deadline(), "inspection_confirm")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => {
                    mongodb::error::Error::custom("member write admission deadline exceeded")
                }
                AdmittedOpenError::Driver(error) => error,
            })?;
        let started = match &admission {
            Some(admitted) => admitted.scope(start_transaction(&mut session)).await,
            None => start_transaction(&mut session).await,
        };
        if let Err(error) = started {
            if let Some(admitted) = admission {
                admitted.disarm();
            }
            return Err(error);
        }
        Ok((session, admission))
    }

    async fn apply(&mut self, session: &mut Self::Session) -> Result<bool, FenceError> {
        let (session, admission) = session;
        let run = async {
            self.store
                .fence_agent_effect_transaction(&self.claimed.id, session)
                .await?;
            let locked = self
                .store
                .sandboxes
                .update_one(
                    self.parent.clone(),
                    doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
                )
                .session(&mut *session)
                .await
                .map_err(FenceError::Driver)?;
            if locked.matched_count != 1 {
                return Ok(false);
            }
            let updated = self
                .store
                .agents
                .update_one(
                    self.exact.clone(),
                    doc! {"$set": {format!("{FIELD}.inspection_confirmed"): true}},
                )
                .session(&mut *session)
                .await
                .map_err(FenceError::Driver)?;
            Ok(updated.matched_count == 1)
        };
        match admission {
            Some(admitted) => admitted.scope(run).await,
            None => run.await,
        }
    }

    async fn abort(&mut self, session: &mut Self::Session) -> Result<(), OwnershipError> {
        let (session, admission) = session;
        let result = match admission.as_ref() {
            Some(admitted) => admitted.scope(session.abort_guarded()).await,
            None => session.abort_guarded().await,
        };
        if let Some(admitted) = admission.take() {
            admitted.disarm();
        }
        result.map_err(ownership_unavailable)
    }

    async fn commit(&mut self, session: &mut Self::Session) -> (CommitOutcome, Option<Timestamp>) {
        let (session, admission) = session;
        let outcome = match admission.as_ref() {
            Some(admitted) => admitted.scope(commit_transaction(session)).await,
            None => commit_transaction(session).await,
        };
        if let Some(admitted) = admission.take() {
            admitted.disarm();
        }
        (outcome, session.operation_time())
    }

    async fn reconcile_unknown(
        &mut self,
        operation_time: Option<Timestamp>,
    ) -> Result<Option<()>, OwnershipError> {
        let mut confirmed = self.exact.clone();
        confirmed.remove("$expr");
        let marker = confirmed
            .get_document_mut(FIELD)
            .map_err(ownership_unavailable)?;
        marker.insert("inspection_confirmed", true);
        cma_kit_mongo::guarded::read_after_unknown_commit(
            &self.store.client,
            &self.store.agents,
            operation_time,
            confirmed,
            std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
        )
        .await
        .map(|durable| durable.map(|_| ()))
        .map_err(ownership_unavailable)
    }
}

async fn run_confirm<D: ConfirmTransactionDriver>(driver: &mut D) -> Result<(), OwnershipError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(ownership_unavailable(error)),
        };
        match driver.apply(&mut session).await {
            Ok(true) => match driver.commit(&mut session).await {
                (CommitOutcome::Committed, _) => return Ok(()),
                (CommitOutcome::Retry(_), _) => continue,
                (CommitOutcome::Unknown(error), operation_time) => {
                    drop(session);
                    return driver
                        .reconcile_unknown(operation_time)
                        .await?
                        .ok_or_else(|| ownership_unavailable(error));
                }
                (CommitOutcome::Failed(error), _) => return Err(ownership_unavailable(error)),
            },
            other => {
                driver.abort(&mut session).await?;
                match other {
                    Err(FenceError::Driver(ref error)) if is_transient(error) => continue,
                    Err(error) => return Err(ownership_unavailable(error.into_store())),
                    Ok(false) => return Err(OwnershipError::Stale),
                    Ok(true) => unreachable!(),
                }
            }
        }
    }
    Err(OwnershipError::Unavailable(
        "inspection park confirmation transaction did not settle".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::error::{
        Error, ErrorKind, WriteConcernError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    };
    use std::collections::VecDeque;

    fn driver_error(code: i32, labels: &[&str]) -> Error {
        let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
            "code": code, "codeName": "WriteConflict", "errmsg": "synthetic",
            "errorLabels": labels,
        })
        .unwrap();
        Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
    }

    enum Step {
        StartErr(Error),
        Apply(Result<bool, FenceError>),
        Commit(CommitOutcome),
    }

    struct FakeDriver {
        steps: VecDeque<Step>,
        reconcile: bool,
        operation_time: Option<Timestamp>,
        readback_time: Option<Timestamp>,
        starts: usize,
        aborts: usize,
        reconciles: usize,
    }

    impl FakeDriver {
        fn new(steps: Vec<Step>, reconcile: bool) -> Self {
            Self {
                steps: steps.into(),
                reconcile,
                operation_time: None,
                readback_time: None,
                starts: 0,
                aborts: 0,
                reconciles: 0,
            }
        }
    }

    impl ConfirmTransactionDriver for FakeDriver {
        type Session = ();

        async fn start(&mut self) -> Result<(), Error> {
            self.starts += 1;
            if matches!(self.steps.front(), Some(Step::StartErr(_))) {
                let Some(Step::StartErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                return Err(error);
            }
            Ok(())
        }

        async fn apply(&mut self, _: &mut ()) -> Result<bool, FenceError> {
            if matches!(self.steps.front(), Some(Step::Apply(_))) {
                let Some(Step::Apply(outcome)) = self.steps.pop_front() else {
                    unreachable!()
                };
                return outcome;
            }
            Ok(true)
        }

        async fn abort(&mut self, _: &mut ()) -> Result<(), OwnershipError> {
            self.aborts += 1;
            Ok(())
        }

        async fn commit(&mut self, _: &mut ()) -> (CommitOutcome, Option<Timestamp>) {
            match self.steps.pop_front().expect("unexpected commit") {
                Step::Commit(outcome) => (outcome, self.operation_time),
                _ => panic!("expected commit outcome"),
            }
        }

        async fn reconcile_unknown(
            &mut self,
            operation_time: Option<Timestamp>,
        ) -> Result<Option<()>, OwnershipError> {
            self.reconciles += 1;
            self.readback_time = operation_time;
            Ok(self.reconcile.then_some(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn retries_write_conflict_and_commit_retry_with_abort_guard() {
        let mut driver = FakeDriver::new(
            vec![
                Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
                Step::Apply(Err(FenceError::Driver(driver_error(
                    112,
                    &[TRANSIENT_TRANSACTION_ERROR],
                )))),
                Step::Commit(CommitOutcome::Retry(driver_error(
                    112,
                    &[TRANSIENT_TRANSACTION_ERROR],
                ))),
                Step::Commit(CommitOutcome::Committed),
            ],
            false,
        );
        run_confirm(&mut driver).await.unwrap();
        assert_eq!(driver.starts, 4);
        assert_eq!(driver.aborts, 1);
        assert_eq!(driver.reconciles, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_commit_reconciles_by_readback_without_retrying() {
        for durable in [true, false] {
            let mut driver = FakeDriver::new(
                vec![Step::Commit(CommitOutcome::Unknown(driver_error(
                    112,
                    &[UNKNOWN_TRANSACTION_COMMIT_RESULT],
                )))],
                durable,
            );
            let at = Timestamp {
                time: 17,
                increment: 4,
            };
            driver.operation_time = Some(at);
            let result = run_confirm(&mut driver).await;
            if durable {
                assert!(result.is_ok());
            } else {
                assert!(
                    matches!(result, Err(OwnershipError::Unavailable(detail)) if detail.contains("synthetic"))
                );
            }
            assert_eq!(driver.readback_time, Some(at));
            assert_eq!(driver.starts, 1);
            assert_eq!(driver.aborts, 0);
            assert_eq!(driver.reconciles, 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stale_domain_and_exhaustion_abort_and_do_not_spin() {
        let mut stale = FakeDriver::new(vec![Step::Apply(Ok(false))], false);
        assert!(matches!(
            run_confirm(&mut stale).await,
            Err(OwnershipError::Stale)
        ));
        assert_eq!((stale.starts, stale.aborts), (1, 1));

        let mut conflict = FakeDriver::new(
            vec![Step::Apply(Err(FenceError::Domain(
                SandboxStoreError::Conflict,
            )))],
            false,
        );
        assert!(matches!(
            run_confirm(&mut conflict).await,
            Err(OwnershipError::Unavailable(_))
        ));
        assert_eq!((conflict.starts, conflict.aborts), (1, 1));

        let mut exhausted = FakeDriver::new(
            (0..TRANSACTION_ATTEMPTS)
                .map(|_| {
                    Step::Apply(Err(FenceError::Driver(driver_error(
                        112,
                        &[TRANSIENT_TRANSACTION_ERROR],
                    ))))
                })
                .collect(),
            false,
        );
        assert!(matches!(
            run_confirm(&mut exhausted).await,
            Err(OwnershipError::Unavailable(_))
        ));
        assert_eq!(
            (exhausted.starts, exhausted.aborts),
            (TRANSACTION_ATTEMPTS, TRANSACTION_ATTEMPTS)
        );
    }
}
