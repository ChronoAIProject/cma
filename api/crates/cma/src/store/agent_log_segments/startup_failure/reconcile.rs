//! Unknown-commit witness reconciliation for startup rollback operations.
use super::*;

impl Failure<'_> {
    pub(super) async fn reconcile(
        &self,
        store: &MongoSandboxStore,
        reservation: &Document,
        commit_unknown: bool,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.rollback.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let result = self.read_witness(store, &mut scope, reservation).await;
        let session = scope.release();
        if matches!(result, Ok(Some(Confirmed::Replayed(())))) {
            if matches!(commit_transaction(session).await, CommitOutcome::Committed) {
                return Ok(if (self.rollback.scope_is_current)() {
                    Confirmed::Replayed(())
                } else {
                    Confirmed::Superseded
                });
            }
        } else {
            session.abort_guarded().await.map_err(unavailable)?;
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
    }
}

impl Rollback<'_> {
    pub(super) async fn reconcile_reservation(
        &self,
        store: &MongoSandboxStore,
        bound_reservation: &Document,
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let result = self
            .read_reservation_witness(store, &mut scope, bound_reservation)
            .await;
        let session = scope.release();
        match result {
            Ok(Some(Some(plan))) => {
                if matches!(commit_transaction(session).await, CommitOutcome::Committed) {
                    return Ok(if (self.scope_is_current)() {
                        Some(plan)
                    } else {
                        None
                    });
                }
                Err(SandboxStoreError::Unavailable(
                    "Agent Purge reservation outcome is unconfirmed".into(),
                ))
            }
            other => {
                session.abort_guarded().await.map_err(unavailable)?;
                match other.map_err(ApplyError::into_store)? {
                    Some(plan) => Ok(plan),
                    None => Err(SandboxStoreError::Unavailable(
                        "Agent Purge reservation outcome is unconfirmed".into(),
                    )),
                }
            }
        }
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
    pub(crate) async fn reconcile_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        expected: &Document,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        let store = &self.store;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let outcome = async {
            match scope
                .check_lifecycle_fence(&store.agents, claim.agent.id.as_str(), claim.lease.op_fence)
                .await?
            {
                FenceCheck::StaleFence => return Ok(Some(Confirmed::StaleFence)),
                FenceCheck::Superseded => return Ok(Some(Confirmed::Superseded)),
                FenceCheck::Current => {}
            }
            if !scope_is_current() {
                return Ok(Some(Confirmed::Superseded));
            }
            let row = scope.find_one(&store.agents, expected.clone()).await?;
            Ok::<_, ApplyError>(
                row.filter(|row| {
                    row.get(reservation::STARTUP_HOLD) == expected.get(reservation::STARTUP_HOLD)
                })
                .map(|_| Confirmed::Replayed(())),
            )
        }
        .await;
        let session = scope.release();
        if matches!(outcome, Ok(Some(Confirmed::Replayed(())))) {
            return match commit_transaction(session).await {
                CommitOutcome::Committed if scope_is_current() => Ok(Some(Confirmed::Replayed(()))),
                CommitOutcome::Committed => Ok(Some(Confirmed::Superseded)),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(unavailable(error)),
            };
        }
        session.abort_guarded().await.map_err(unavailable)?;
        outcome.map_err(ApplyError::into_store)
    }
}
