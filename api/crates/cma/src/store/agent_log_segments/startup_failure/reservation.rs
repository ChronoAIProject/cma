//! Schedule a startup hold in the application's admitted session. Core Store plans and writes the hold.
use super::*;

pub(super) use cma_core_store::agent_log_segments::startup_failure::reservation::STARTUP_HOLD;

impl MongoAgentStartupCustody {
    pub(crate) async fn schedule_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        retry_not_before_ms: i64,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut rollback_context = context.clone();
        rollback_context.lease.phase = OpExecPhase::FencingRollback;
        let custody = Rollback(StartupCustody {
            claim,
            context: &rollback_context,
            scope_is_current,
        });
        if context.lease != claim.lease
            || context.lease.phase != OpExecPhase::Executing
            || !custody.matches_claim()
            || !scope_is_current()
        {
            return Ok(Confirmed::Superseded);
        }
        let custody = Rollback(StartupCustody {
            context,
            ..*custody
        });
        let store = &self.store;
        let deadline = self.deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, isolated, quarantine) = reconcile::open_quarantined_admitted_session(
                store,
                &claim.lease.owner_member,
                deadline,
                "startup_hold",
            )
            .await?;
            let outcome = crate::store::work_publication::scope_if_active(
                &isolated,
                quarantine.run(async {
                    if Instant::now() >= deadline {
                        return Err(SandboxStoreError::Conflict);
                    }
                    session.arm();
                    let mut scope =
                        match timeout_at(deadline, TransactionScope::start(session.as_mut())).await
                        {
                            Ok(Ok(scope)) => scope,
                            Ok(Err(error)) => {
                                session.disarm();
                                return Err(unavailable(error));
                            }
                            Err(_) => {
                                session.quarantine();
                                return Err(SandboxStoreError::Conflict);
                            }
                        };
                    let result = timeout_at(
                        deadline,
                        custody.write_hold(&isolated, &mut scope, retry_not_before_ms),
                    )
                    .await;
                    let _ = scope.release();
                    let expected = match result {
                        Ok(Ok(Confirmed::Applied(expected))) => expected,
                        Err(_) => {
                            session.quarantine();
                            return Err(SandboxStoreError::Conflict);
                        }
                        Ok(other) => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            if matches!(&other, Err(ApplyError::Driver(err)) if is_transient(err)) {
                                return Ok(None);
                            }
                            return other
                                .map(|outcome| match outcome {
                                    Confirmed::StaleFence => Some(Ok(Confirmed::StaleFence)),
                                    Confirmed::Superseded => Some(Ok(Confirmed::Superseded)),
                                    _ => unreachable!(),
                                })
                                .map_err(ApplyError::into_store);
                        }
                    };
                    if Instant::now() >= deadline {
                        session.quarantine();
                        return Err(SandboxStoreError::Conflict);
                    }
                    match reconcile::commit_before_deadline(&mut session, deadline).await {
                        Some(CommitOutcome::Committed) => Ok(Some(Ok(Confirmed::Applied(())))),
                        Some(CommitOutcome::Retry(_)) => Ok(None),
                        Some(CommitOutcome::Unknown(error)) => {
                            Ok(Some(Err((expected, unavailable(error)))))
                        }
                        None => Ok(Some(Err((
                            expected,
                            SandboxStoreError::Unavailable(
                                "Agent startup hold commit remains unconfirmed".into(),
                            ),
                        )))),
                        Some(CommitOutcome::Failed(error)) => Err(unavailable(error)),
                    }
                }),
            )
            .await?;
            drop(isolated);
            drop(session);
            match outcome {
                None => continue,
                Some(Ok(confirmed)) => return Ok(confirmed),
                Some(Err((expected, error))) => {
                    return self
                        .reconcile_startup_hold_until(claim, &expected, scope_is_current, deadline)
                        .await?
                        .ok_or(error);
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}
