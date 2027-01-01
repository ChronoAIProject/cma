//! Unknown-commit witness reconciliation for startup rollback operations.
use super::*;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::transaction_terminal::QuarantineScope;

/// Reserve bounded cleanup capacity immediately before admitting a member write
/// or opening a session so genuinely saturated cleanup fails immediately with
/// [`SandboxStoreError::TransactionCleanupCapacityExhausted`] without hoarding
/// `MemberPermit`s.
pub(super) async fn open_quarantined_admitted_session(
    store: &MongoSandboxStore,
    member: &str,
    deadline: Instant,
    operation: &'static str,
) -> Result<(QuarantinedSession, MongoSandboxStore, QuarantineScope), SandboxStoreError> {
    let slot = store
        .transaction_quarantine
        .try_reserve()
        .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
    let epoch = store
        .transaction_quarantine
        .checkout_client()
        .map_err(unavailable)?;
    let isolated = store.with_isolated_client(epoch.client());
    let (session, admission) = match timeout_at(
        deadline,
        isolated.open_admitted_session(Some(member), deadline, operation),
    )
    .await
    {
        Ok(result) => result.map_err(AdmittedOpenError::into_conflict::<SandboxStoreError>)?,
        Err(_) => return Err(SandboxStoreError::Conflict),
    };
    let (session, quarantine) =
        QuarantinedSession::with_admission(session.disarm(), epoch, slot, admission);
    Ok((session, isolated, quarantine))
}

async fn open_quarantined_session(
    store: &MongoSandboxStore,
    deadline: Instant,
) -> Result<Option<(QuarantinedSession, MongoSandboxStore, QuarantineScope)>, SandboxStoreError> {
    let slot = store
        .transaction_quarantine
        .try_reserve()
        .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
    let epoch = store
        .transaction_quarantine
        .checkout_client()
        .map_err(unavailable)?;
    let session = match timeout_at(deadline, epoch.client().start_session()).await {
        Ok(Ok(session)) => session,
        Ok(Err(error)) => return Err(unavailable(error)),
        Err(_) => return Ok(None),
    };
    let isolated = store.with_isolated_client(epoch.client());
    let (session, quarantine) = QuarantinedSession::new(session, epoch, slot);
    Ok(Some((session, isolated, quarantine)))
}

pub(super) async fn abort_before_deadline(
    session: &mut QuarantinedSession,
    deadline: Instant,
) -> Result<(), SandboxStoreError> {
    match timeout_at(deadline, session.as_mut().abort_guarded()).await {
        Ok(Ok(())) => {
            session.disarm();
            Ok(())
        }
        Ok(Err(error)) => {
            session.disarm();
            Err(unavailable(error))
        }
        Err(_) => {
            session.quarantine();
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(super) async fn commit_before_deadline(
    session: &mut QuarantinedSession,
    deadline: Instant,
) -> Option<CommitOutcome> {
    match timeout_at(deadline, commit_transaction(session.as_mut())).await {
        Ok(outcome) => {
            session.disarm();
            Some(outcome)
        }
        Err(_) => {
            session.quarantine();
            None
        }
    }
}

impl Failure<'_> {
    pub(super) async fn reconcile(
        &self,
        store: &MongoSandboxStore,
        reservation: &Document,
        commit_unknown: bool,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.rollback.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let on_timeout = || {
            if commit_unknown {
                SandboxStoreError::Unavailable(
                    "Agent startup failure commit remains unconfirmed".into(),
                )
            } else {
                SandboxStoreError::Conflict
            }
        };
        if Instant::now() >= deadline {
            return Err(on_timeout());
        }
        let Some((mut session, isolated, quarantine)) =
            open_quarantined_session(store, deadline).await?
        else {
            return Err(on_timeout());
        };
        let result = crate::store::work_publication::scope_if_active(
            &isolated,
            quarantine.run(async {
                session.arm();
                let mut scope =
                    match timeout_at(deadline, TransactionScope::start(session.as_mut())).await {
                        Ok(Ok(scope)) => scope,
                        Ok(Err(error)) => {
                            session.disarm();
                            return Err(unavailable(error));
                        }
                        Err(_) => {
                            session.quarantine();
                            return Err(on_timeout());
                        }
                    };
                let result = match timeout_at(
                    deadline,
                    self.read_witness(&isolated, &mut scope, reservation),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => {
                        let _ = scope.release();
                        session.quarantine();
                        return Err(on_timeout());
                    }
                };
                let _ = scope.release();
                if matches!(result, Ok(Some(Confirmed::Replayed(())))) {
                    if matches!(
                        commit_before_deadline(&mut session, deadline).await,
                        Some(CommitOutcome::Committed)
                    ) {
                        return Ok(if (self.rollback.scope_is_current)() {
                            Confirmed::Replayed(())
                        } else {
                            Confirmed::Superseded
                        });
                    }
                } else {
                    match timeout_at(deadline, session.as_mut().abort_guarded()).await {
                        Ok(Ok(())) => session.disarm(),
                        Ok(Err(error)) => {
                            session.disarm();
                            return Err(unavailable(error));
                        }
                        Err(_) => {
                            session.quarantine();
                            return Err(on_timeout());
                        }
                    }
                    if let Some(outcome) = result.map_err(ApplyError::into_store)? {
                        return Ok(outcome);
                    }
                    if !commit_unknown {
                        return Ok(Confirmed::Superseded);
                    }
                }
                Err(SandboxStoreError::Unavailable(
                    "Agent startup failure commit remains unconfirmed".into(),
                ))
            }),
        )
        .await;
        drop(isolated);
        drop(session);
        result
    }
}

impl Rollback<'_> {
    pub(super) async fn reconcile_reservation(
        &self,
        store: &MongoSandboxStore,
        bound_reservation: &Document,
        deadline: Instant,
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        let unconfirmed = || {
            SandboxStoreError::Unavailable("Agent Purge reservation outcome is unconfirmed".into())
        };
        if Instant::now() >= deadline {
            return Err(unconfirmed());
        }
        let Some((mut session, isolated, quarantine)) =
            open_quarantined_session(store, deadline).await?
        else {
            return Err(unconfirmed());
        };
        let result = crate::store::work_publication::scope_if_active(
            &isolated,
            quarantine.run(async {
                session.arm();
                let mut scope =
                    match timeout_at(deadline, TransactionScope::start(session.as_mut())).await {
                        Ok(Ok(scope)) => scope,
                        Ok(Err(error)) => {
                            session.disarm();
                            return Err(unavailable(error));
                        }
                        Err(_) => {
                            session.quarantine();
                            return Err(unconfirmed());
                        }
                    };
                let result = match timeout_at(
                    deadline,
                    self.read_reservation_witness(&isolated, &mut scope, bound_reservation),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => {
                        let _ = scope.release();
                        session.quarantine();
                        return Err(unconfirmed());
                    }
                };
                let _ = scope.release();
                match result {
                    Ok(Some(Some(plan))) => {
                        match commit_before_deadline(&mut session, deadline).await {
                            Some(CommitOutcome::Committed) => Ok(if (self.scope_is_current)() {
                                Some(plan)
                            } else {
                                None
                            }),
                            _ => Err(unconfirmed()),
                        }
                    }
                    other => {
                        match timeout_at(deadline, session.as_mut().abort_guarded()).await {
                            Ok(Ok(())) => session.disarm(),
                            Ok(Err(error)) => {
                                session.disarm();
                                return Err(unavailable(error));
                            }
                            Err(_) => {
                                session.quarantine();
                                return Err(unconfirmed());
                            }
                        }
                        match other.map_err(ApplyError::into_store)? {
                            Some(plan) => Ok(plan),
                            None => Err(unconfirmed()),
                        }
                    }
                }
            }),
        )
        .await;
        drop(isolated);
        drop(session);
        result
    }

    async fn read_reservation_witness(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        bound_reservation: &Document,
    ) -> Result<Option<Option<ReservedPurge>>, ApplyError> {
        if !(self.scope_is_current)() {
            return Ok(Some(None));
        }
        let lease = &self.context.lease;
        let id = self.claim.agent.id.as_str();
        match check_fence(&store.agents, scope.session(), id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence | FenceCheck::Superseded => return Ok(Some(None)),
        }
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        filter.insert("startup_purge_reservation", bound_reservation);
        let Some(row) = scope.find_one(&store.agents, filter).await? else {
            return Ok(None);
        };
        if row.contains_key(WORKTREE_REFUSAL)
            || row.get_document("startup_purge_reservation").ok() != Some(bound_reservation)
        {
            return Ok(None);
        }
        let expected = self.bind_open_pin(&row, &self.reservation()?)?;
        if &expected != bound_reservation {
            return Ok(None);
        }
        let current = read_agent(&row)?;
        if !self
            .matches_claimed_agent(store, scope, &row, &current)
            .await?
            || !self
                .hierarchy_matches_read_only(store, scope, &current)
                .await?
        {
            return Ok(None);
        }
        let mut plan = self.purge_plan()?;
        plan.open_payload_sha256 = bound_reservation
            .get_str("open_payload_sha256")
            .ok()
            .map(str::to_owned);
        Ok(Some(Some(plan)))
    }

    async fn hierarchy_matches_read_only(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let claim = self.claim;
        let Some(hierarchy) = startup_hierarchy(store, agent, scope.session()).await? else {
            return Ok(false);
        };
        Ok(hierarchy.sandbox_fence == claim.sandbox_fence
            && hierarchy.workspace_fence == claim.workspace_fence
            && hierarchy.sandbox.runtime == claim.sandbox.runtime
            && hierarchy.sandbox.lifecycle.home == claim.sandbox.lifecycle.home
            && hierarchy.workspace == claim.workspace
            && hierarchy.worktree == claim.worktree
            && (self.scope_is_current)())
    }
}

impl MongoAgentStartupCustody {
    #[cfg(test)]
    pub(crate) async fn reconcile_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        expected: &Document,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        self.reconcile_startup_hold_until(claim, expected, scope_is_current, self.deadline())
            .await
    }

    pub(super) async fn reconcile_startup_hold_until(
        &self,
        claim: &AgentStartupClaim,
        expected: &Document,
        scope_is_current: &(dyn Fn() -> bool + Sync),
        deadline: Instant,
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        if Instant::now() >= deadline {
            return Ok(None);
        }
        let store = &self.store;
        let Some((mut session, isolated, quarantine)) =
            open_quarantined_session(store, deadline).await?
        else {
            return Ok(None);
        };
        let result = crate::store::work_publication::scope_if_active(
            &isolated,
            quarantine.run(async {
                session.arm();
                let mut scope =
                    match timeout_at(deadline, TransactionScope::start(session.as_mut())).await {
                        Ok(Ok(scope)) => scope,
                        Ok(Err(error)) => {
                            session.disarm();
                            return Err(unavailable(error));
                        }
                        Err(_) => {
                            session.quarantine();
                            return Ok(None);
                        }
                    };
                let outcome = match timeout_at(deadline, async {
                    match scope
                        .check_lifecycle_fence(
                            &isolated.agents,
                            claim.agent.id.as_str(),
                            claim.lease.op_fence,
                        )
                        .await?
                    {
                        FenceCheck::StaleFence => return Ok(Some(Confirmed::StaleFence)),
                        FenceCheck::Superseded => return Ok(Some(Confirmed::Superseded)),
                        FenceCheck::Current => {}
                    }
                    if !scope_is_current() {
                        return Ok(Some(Confirmed::Superseded));
                    }
                    let row = scope.find_one(&isolated.agents, expected.clone()).await?;
                    Ok::<_, ApplyError>(
                        row.filter(|row| {
                            row.get(reservation::STARTUP_HOLD)
                                == expected.get(reservation::STARTUP_HOLD)
                        })
                        .map(|_| Confirmed::Replayed(())),
                    )
                })
                .await
                {
                    Ok(outcome) => outcome,
                    Err(_) => {
                        let _ = scope.release();
                        session.quarantine();
                        return Ok(None);
                    }
                };
                let _ = scope.release();
                if matches!(outcome, Ok(Some(Confirmed::Replayed(())))) {
                    return match commit_before_deadline(&mut session, deadline).await {
                        Some(CommitOutcome::Committed) if scope_is_current() => {
                            Ok(Some(Confirmed::Replayed(())))
                        }
                        Some(CommitOutcome::Committed) => Ok(Some(Confirmed::Superseded)),
                        Some(
                            CommitOutcome::Retry(error)
                            | CommitOutcome::Unknown(error)
                            | CommitOutcome::Failed(error),
                        ) => Err(unavailable(error)),
                        None => Ok(None),
                    };
                }
                match timeout_at(deadline, session.as_mut().abort_guarded()).await {
                    Ok(Ok(())) => session.disarm(),
                    Ok(Err(error)) => {
                        session.disarm();
                        return Err(unavailable(error));
                    }
                    Err(_) => {
                        session.quarantine();
                        return Ok(None);
                    }
                }
                outcome.map_err(ApplyError::into_store)
            }),
        )
        .await;
        drop(isolated);
        drop(session);
        result
    }
}
