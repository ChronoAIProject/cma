//! Retire local task state before recording an advisory rediscovery hint.
use super::*;
use tokio::task::JoinError;

impl ScheduledWork {
    pub(super) fn completed(
        &mut self,
        result: Result<(Id, TaskResult), JoinError>,
        admitted: Option<&Notify>,
    ) {
        let task_id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        let metadata = self.kinds.remove(&task_id);
        let phase = metadata
            .as_ref()
            .map_or("execution", |task| task.attempt.phase());
        let outcome = match &result {
            Ok((_, Ok(_))) => "ok",
            Ok((_, Err(_))) => "error",
            Err(_) => "terminated",
        };
        crate::telemetry::worker::completed("agents", phase, outcome);
        if let Some(task) = &metadata {
            match &task.kind {
                TaskKind::Due => self.polling = false,
                TaskKind::Reconcile => self.reconciling = false,
                TaskKind::ClaimRetryReap => self.claim_retries.reaping = false,
                TaskKind::Agent(id) => {
                    self.in_flight.remove(id);
                    if admitted.is_some() {
                        if let Ok((_, Err(error))) = &result {
                            if let Some(revision) = error.workspace_wait_retry_revision {
                                self.claim_retries.submit(id, revision, task.attempt.id());
                            }
                        }
                    }
                    let (slot_result, wake, hint_id) = match &result {
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::RediscoverDueWait)))) => {
                            self.claim_retries.finish(id);
                            let (wake, hint_id) = self.submit_rediscovery(&task.attempt, admitted);
                            ("rediscover_due_wait", wake, hint_id)
                        }
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::Completed)))) => {
                            self.claim_retries.finish(id);
                            ("completed", "none", None)
                        }
                        Ok((
                            _,
                            Ok(TaskOutput::Agent(ScheduleOutcome::WorkspaceWaitRetrySuperseded)),
                        )) => {
                            self.claim_retries.finish(id);
                            ("workspace_wait_retry_superseded", "none", None)
                        }
                        Ok((_, Ok(TaskOutput::Agent(ScheduleOutcome::Idle)))) => {
                            ("idle", "none", None)
                        }
                        _ => (outcome, "none", None),
                    };
                    diagnostics::slot_released(&task.attempt, slot_result, wake, hint_id);
                }
            }
        }
        match result {
            Ok((_, Ok(TaskOutput::ReapedClaimRetries(superseded)))) => {
                self.claim_retries.finish_reap(superseded);
            }
            Ok((_, Ok(TaskOutput::Reconciled(complete)))) => {
                self.reconciliation_pending = !complete;
            }
            Ok((_, Ok(TaskOutput::Due(ids)))) => {
                self.discovery_empty = ids.is_empty();
                self.enqueued_at = Instant::now();
                self.queued_discovery_id = metadata.as_ref().map(|task| task.attempt.id());
                self.queued = ids
                    .into_iter()
                    .take(usize::from(MAX_PAGE_SIZE))
                    .filter(|id| !self.in_flight.contains(id))
                    .collect();
            }
            Ok((_, Ok(TaskOutput::Completed(completed)))) if completed > 0 => {
                tracing::debug!(completed, "agent lifecycle work completed");
            }
            Ok((_, Ok(_))) => {}
            Ok((_, Err(error))) => {
                diagnostics::failed(&error.observation);
                drop(error.into_compatibility());
            }
            Err(error) => {
                let fallback;
                let attempt = match &metadata {
                    Some(task) => &task.attempt,
                    None => {
                        fallback = LifecycleAttempt::new(Phase::Execution, None);
                        &fallback
                    }
                };
                diagnostics::failed(&attempt.terminated(error.is_panic()));
            }
        }
    }

    fn submit_rediscovery(
        &mut self,
        attempt: &LifecycleAttempt,
        admitted: Option<&Notify>,
    ) -> (&'static str, Option<Uuid>) {
        let Some(admitted) = admitted else {
            return ("shutdown", None);
        };
        // The first release labels the pending hint until a new discovery starts.
        let (outcome, hint_id) = match self.pending_rediscovery {
            Some(hint) => ("coalesced", hint.id),
            None => {
                let id = attempt.id();
                self.pending_rediscovery = Some(RediscoveryHint {
                    id,
                    submitted: Instant::now(),
                });
                ("submitted", id)
            }
        };
        admitted.notify_one();
        (outcome, Some(hint_id))
    }
}
