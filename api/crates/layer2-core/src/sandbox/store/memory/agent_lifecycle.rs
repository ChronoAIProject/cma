use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::{
    AgentAdmission, AgentConnectionRecoveryCandidate, AgentStartupClaim, AgentStartupPublication,
    AgentStartupReady, AgentWorkClaimError, AgentWorkDiscovery, AgentWorkMutation,
    AgentWorkerStore, PendingAgentWork, StartupWorkFilter,
};
use crate::sandbox::{AgentStatus, WorkspaceStatus};

mod commit;
pub(super) mod startup;

fn due_control<'a>(agent: &'a Agent, now: &str, now_ms: i64) -> Option<&'a ActiveOpLease> {
    agent.operation_lease().filter(|lease| {
        if lease.op_kind == MajorOpKind::DeleteAgent {
            return cma_operation_runner::fenced_timeout::delete_settlement_rules::delete_memory_due(
                agent.status,
                agent.operation_fence(),
                &agent.work.ready_at,
                &lease.observe(),
                now,
                now_ms,
            );
        }
        matches!(
            (agent.status, lease.op_kind),
            (AgentStatus::Stopping, MajorOpKind::StopAgent)
                | (AgentStatus::Restarting, MajorOpKind::RestartAgent)
        ) && lease.op_fence == agent.operation_fence()
            && lease.op_fence > 0
            && agent.work.ready_at.as_str() <= now
            && if lease.owner_member == "unclaimed" {
                lease.phase == OpExecPhase::Executing && lease.originating_fence() == lease.op_fence
            } else {
                lease.lease_until_ms <= now_ms
            }
    })
}

fn due_skill(agent: &Agent, now: &str) -> bool {
    agent.status == AgentStatus::Ready
        && agent.requested_stop_reason.is_none()
        && agent.work.skill_is_due(now)
}

fn work_time_ms(now: &str) -> Result<i64, SandboxStoreError> {
    crate::seconds_from_rfc3339(now)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1_000))
        .ok_or(SandboxStoreError::InvalidTransaction(
            "invalid Agent work time",
        ))
}

pub(super) fn verify_startup_replay(
    state: &State,
    agent: &AgentId,
    admission: &AgentAdmission,
) -> Result<(), SandboxStoreError> {
    let Some(startup) = state.agent_startup.get(agent) else {
        let retained = state
            .agents
            .get(agent)
            .and_then(|agent| agent.conversation.first_message.as_ref());
        return if admission.first_message.as_ref().is_none_or(|expected| {
            retained.is_some_and(|first| {
                first.purpose == expected.purpose && first.payload_sha256 == expected.payload_sha256
            })
        }) {
            Ok(())
        } else {
            Err(SandboxStoreError::AgentCreationConflict)
        };
    };
    let purpose = startup
        .first_command
        .as_ref()
        .filter(|first| first.admission_key == admission.creation_key)
        .map(|first| first.input.purpose);
    if purpose != admission.first_message.as_ref().map(|first| first.purpose) {
        return Err(SandboxStoreError::AgentCreationConflict);
    }
    if let Some(first) = &startup.first_command {
        let id = &first.record.receipt.envelope.command_id;
        let exact = state.agent_commands.get(id).is_some_and(|command| {
            command.receipt == first.record.receipt
                && first.interruption.as_ref().is_none_or(|interruption| {
                    command.status == crate::sandbox::agent_io::AgentResponseStatus::Cancelled
                        && state
                            .agents
                            .get(agent)
                            .is_some_and(|agent| interruption.matches(agent))
                })
        });
        if !exact {
            return Err(SandboxStoreError::Corrupt(
                "startup command custody disagrees with admission".into(),
            ));
        }
    }
    Ok(())
}

#[async_trait]
impl AgentWorkerStore for InMemorySandboxStore {
    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        now: std::time::SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit)
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        let now_ms = startup::millis(now);
        let now = crate::rfc3339_at(now);
        let state = self.lock();
        let mut entries: Vec<_> = state
            .agents
            .values()
            .filter(|agent| startup::is_due(&state, agent, &now, now_ms))
            .filter(|agent| {
                let expired = state.agent_startup[&agent.id]
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.deadline_at_ms <= now_ms);
                if expired {
                    !matches!(filter.startup, StartupWorkFilter::Probe(_))
                } else {
                    startup::includes(&state, agent, filter)
                }
            })
            .filter_map(|agent| {
                let candidate = ScopedCandidate {
                    id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                    shard_id: crate::sandbox_shard_id(agent.sandbox_id.as_str()),
                    placement_revision: scope.placement_revision,
                };
                let key = (agent.work.ready_at.clone(), agent.id.clone());
                (scope.accepts(&candidate) && after.is_none_or(|cursor| key > cursor.after))
                    .then_some((key, candidate))
            })
            .collect();
        entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let next = (entries.len() > usize::from(limit)).then(|| ScopedCursor {
            placement_revision: scope.placement_revision,
            after: entries[usize::from(limit) - 1].0.clone(),
        });
        entries.truncate(usize::from(limit));
        Ok(DuePage {
            candidates: entries
                .into_iter()
                .map(|(_, candidate)| candidate)
                .collect(),
            next,
        })
    }

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: std::time::SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        startup::claim(&mut self.lock(), scope, candidate, now, retry_revision)
            .map_err(AgentWorkClaimError::from)
    }

    async fn due_skills_in(
        &self,
        scope: &WorkScope<'_>,
        now: std::time::SystemTime,
        limit: u16,
        receiver_holds: &std::collections::BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.protocol != crate::agent_ownership::PROTOCOL_VERSION {
            return Ok(Vec::new());
        }
        let now = crate::rfc3339_at(now);
        let state = self.lock();
        let mut candidates: Vec<_> = state
            .agents
            .values()
            .filter(|agent| !receiver_holds.contains(&agent.id) && due_skill(agent, &now))
            .filter_map(|agent| {
                let candidate = ScopedCandidate {
                    id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                    shard_id: crate::sandbox_shard_id(agent.sandbox_id.as_str()),
                    placement_revision: scope.placement_revision,
                };
                scope
                    .accepts(&candidate)
                    .then_some((&agent.work.ready_at, candidate))
            })
            .collect();
        candidates.sort_unstable_by(|(left_at, left), (right_at, right)| {
            (left_at, &left.id).cmp(&(right_at, &right.id))
        });
        Ok(candidates
            .into_iter()
            .take(usize::from(limit))
            .map(|(_, candidate)| candidate)
            .collect())
    }

    async fn claim_skill_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: std::time::SystemTime,
        lease_duration: std::time::Duration,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        if !scope.accepts(candidate)
            || crate::sandbox_shard_id(candidate.sandbox_id.as_str()) != candidate.shard_id
            || scope.protocol != crate::agent_ownership::PROTOCOL_VERSION
            || scope.member_instance_id.trim().is_empty()
            || lease_duration.as_secs() == 0
        {
            return Ok(None);
        }
        let expires_at = now
            .checked_add(lease_duration)
            .ok_or(SandboxStoreError::Conflict)?;
        let now = crate::rfc3339_at(now);
        let mut state = self.lock();
        let Some(current) = state.agents.get(&candidate.id) else {
            return Ok(None);
        };
        if current.sandbox_id != candidate.sandbox_id || !due_skill(current, &now) {
            return Ok(None);
        }
        let mut claimed = current.clone();
        claimed
            .work
            .claim_skill(
                scope.member_instance_id.to_owned(),
                &now,
                crate::rfc3339_at(expires_at),
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let Some(sandbox) = state.sandboxes.get(&current.sandbox_id) else {
            return Ok(None);
        };
        let Some(workspace) = state.workspaces.get(&current.workspace_id) else {
            return Ok(None);
        };
        let Some(worktree) = state.worktrees.get(&current.worktree_id) else {
            return Ok(None);
        };
        if crate::sandbox::store::AgentSkillResultGuard::capture(
            &claimed, sandbox, workspace, worktree,
        )
        .is_err()
        {
            return Ok(None);
        }
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state.agents.insert(claimed.id.clone(), claimed.clone());
        Ok(Some(claimed))
    }

    async fn startup_custody(
        &self,
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        use cma_sandbox_domain::lease::startup_custody::{
            custody_request, startup_custody, StartupCustody,
        };

        let mut state = self.lock();
        Ok((|| {
            let now = startup::millis(std::time::SystemTime::now());
            if !startup::current_hierarchy(&state, claim) {
                return None;
            }
            let startup = state.agent_startup.get_mut(&claim.agent.id)?;
            let receiver_matches = startup.receiver_matches(claim);
            let lease = startup.lease.as_mut()?;
            if !receiver_matches {
                return None;
            }
            match startup_custody(
                &claim.lease,
                Some(lease),
                custody_request(renew, false),
                now,
            ) {
                StartupCustody::Refused => None,
                StartupCustody::Held => Some(lease.clone()),
                StartupCustody::Renewed(renewed) => {
                    *lease = renewed;
                    Some(lease.clone())
                }
            }
        })())
    }

    async fn startup_recovery_custody(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        use cma_sandbox_domain::lease::startup_custody::{
            startup_custody, CustodyRequest, StartupCustody,
        };

        let state = self.lock();
        Ok((|| {
            if !startup::current_hierarchy(&state, claim) {
                return None;
            }
            let custody = state.agent_startup.get(&claim.agent.id)?;
            let lease = custody.lease.as_ref()?;
            let now = startup::millis(std::time::SystemTime::now());
            if !custody.receiver_matches(claim) {
                return None;
            }
            matches!(
                startup_custody(&claim.lease, Some(lease), CustodyRequest::Recover, now),
                StartupCustody::Held
            )
            .then(|| lease.clone())
        })())
    }

    async fn publish_startup_ready(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        appended_at: &str,
    ) -> Result<AgentStartupPublication, SandboxStoreError> {
        startup::publish(&mut self.lock(), claim, proof, appended_at)
    }

    async fn live_agent_connections(
        &self,
        request: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        let values = self
            .lock()
            .agents
            .values()
            .filter_map(AgentConnectionRecoveryCandidate::from_agent)
            .map(|candidate| (candidate.agent_id.to_string(), candidate))
            .collect();
        page(values, request)
    }

    async fn live_agent_connections_in(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
        if after.is_some_and(|cursor| !scope.accepts_cursor(cursor)) {
            return Err(SandboxStoreError::InvalidPage);
        }
        let request = PageRequest::new(limit, after.map(|cursor| cursor.after.to_string()))
            .map_err(|_| SandboxStoreError::InvalidPage)?;
        let values = self
            .lock()
            .agents
            .values()
            .filter_map(AgentConnectionRecoveryCandidate::from_agent)
            .map(|id| ScopedCandidate {
                shard_id: crate::sandbox_shard_id(id.sandbox_id.as_str()),
                sandbox_id: id.sandbox_id.clone(),
                placement_revision: scope.placement_revision,
                id,
            })
            .filter(|candidate| scope.accepts(candidate))
            .map(|candidate| (candidate.id.agent_id.to_string(), candidate))
            .collect();
        let result = page(values, &request)?;
        Ok(DuePage {
            candidates: result.items,
            next: result.next.map(|id| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: AgentId(id),
            }),
        })
    }

    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let now_ms = work_time_ms(now)?;
        let state = self.lock();
        let mut ids: Vec<_> = state
            .agents
            .values()
            .filter(|agent| {
                due_control(agent, now, now_ms).is_some()
                    || (!filter.receiver_holds.contains(&agent.id) && due_skill(agent, now))
            })
            .filter(|agent| filter.startup.includes(agent))
            .filter(|agent| {
                !filter
                    .acquisition_cooldowns
                    .and_then(|cooldowns| cooldowns.get(&agent.id))
                    .is_some_and(|work| PendingAgentWork::from_agent(agent).as_ref() == Some(work))
            })
            .map(|agent| agent.id.clone())
            .collect();
        ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        ids.truncate(usize::from(limit));
        Ok(ids)
    }

    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        let now_ms = work_time_ms(&now)?;
        if holder.trim().is_empty() || holder == "unclaimed" {
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid Agent work holder",
            ));
        }
        let mut state = self.lock();
        let Some(current) = state.agents.get(id) else {
            return Ok(None);
        };
        let control = due_control(current, &now, now_ms);
        if control.is_none() && !due_skill(current, &now) {
            return Ok(None);
        }
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if parent.lifecycle.checkpoint_capture.is_some()
            || (parent.status == crate::sandbox::SandboxStatus::Rotating
                && !parent.restored_connection_is_ready(current))
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        if let Some(previous) = control {
            let lease = if previous.op_kind == MajorOpKind::DeleteAgent {
                use cma_operation_runner::fenced_timeout::{
                    delete_agent_rules::DeleteClaimStore,
                    delete_settlement_rules::{DeleteLeaseWrite, delete_lease_write},
                };

                let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
                    .map_err(|_| SandboxStoreError::Conflict)?;
                match delete_lease_write(
                    DeleteClaimStore::Memory,
                    previous,
                    holder.to_owned(),
                    now_ms,
                    duration,
                ) {
                    DeleteLeaseWrite::Assign {
                        retained,
                        member,
                        expires_ms,
                    } => {
                        let mut lease = retained.clone();
                        lease.owner_member = member;
                        lease.lease_until_ms = expires_ms;
                        Some(lease)
                    }
                    DeleteLeaseWrite::Replace(lease) => Some(lease),
                    DeleteLeaseWrite::Hold | DeleteLeaseWrite::Invalid => None,
                }
            } else if previous.owner_member == "unclaimed" {
                let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
                    .map_err(|_| SandboxStoreError::Conflict)?;
                let mut lease = previous.clone();
                lease.owner_member = holder.to_owned();
                lease.lease_until_ms = now_ms
                    .checked_add(duration)
                    .ok_or(SandboxStoreError::Conflict)?;
                Some(lease)
            } else if previous.owner_member == holder {
                previous.reacquire_expired(now_ms)
            } else {
                previous.take_over(holder.to_owned(), now_ms)
            }
            .ok_or(SandboxStoreError::Conflict)?;
            claimed.hydrate_operation_lease(Some(lease));
        } else {
            claimed
                .work
                .claim_skill(holder.to_owned(), &now, lease_expires_at)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        }
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state.agents.insert(id.clone(), claimed.clone());
        Ok(Some(claimed))
    }

    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(mutation, None, None)
    }

    async fn commit_agent_skill_result(
        &self,
        mutation: AgentWorkMutation,
        guard: crate::sandbox::store::AgentSkillResultGuard,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(mutation, None, Some(&guard))
    }

    async fn commit_agent_work_repeated_failure(
        &self,
        retry: crate::sandbox::store::AgentRepeatedFailure,
        _observed: Option<crate::sandbox::store::AgentRetryObservation>,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(retry.mutation, Some(&retry.marker), None)
    }
}
