use std::time::SystemTime;

use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{AgentWorkDiscovery, SandboxStoreError, StartupWorkFilter};
use layer2_core::AgentId;

use super::{scoped_store_unavailable, AgentWorker};

#[derive(Clone, Copy)]
enum DiscoveryLane {
    Control,
    Startup,
    Skill,
}

const DISCOVERY_LANES: [DiscoveryLane; 3] = [
    DiscoveryLane::Control,
    DiscoveryLane::Startup,
    DiscoveryLane::Skill,
];

#[derive(Default)]
pub(in crate::sandbox::agent_worker) struct StartupDiscovery {
    placement: Option<(String, u32, u64)>,
    after: Option<ScopedCursor<(String, AgentId)>>,
    next_lane: usize,
}

impl StartupDiscovery {
    fn enter(&mut self, scope: &WorkScope<'_>) {
        if self
            .placement
            .as_ref()
            .is_some_and(|(member, protocol, revision)| {
                member == scope.member_instance_id
                    && *protocol == scope.protocol
                    && *revision == scope.placement_revision
            })
        {
            return;
        }
        *self = Self {
            placement: Some((
                scope.member_instance_id.into(),
                scope.protocol,
                scope.placement_revision,
            )),
            ..Self::default()
        };
    }

    async fn page(
        &mut self,
        worker: &AgentWorker,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let directed_probe = matches!(filter.startup, StartupWorkFilter::Probe(_));
        let after = if directed_probe {
            None
        } else {
            self.after.as_ref()
        };
        let page = worker
            .dependencies
            .store
            .due_in(scope, now, after, limit, filter)
            .await?;
        if page.candidates.len() > usize::from(limit)
            || page
                .candidates
                .iter()
                .any(|candidate| !scope.accepts(candidate))
            || page.next.as_ref().is_some_and(|next| {
                !scope.accepts_cursor(next) || after.is_some_and(|after| next.after <= after.after)
            })
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "Invalid scoped Agent startup page",
            ));
        }
        if !directed_probe {
            self.after = page.next;
        }
        Ok(page.candidates)
    }

    async fn startup_page(
        &mut self,
        worker: &AgentWorker,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let Some(holds) = worker.startup_hold_discovery(limit).await else {
            return self.page(worker, scope, now, limit, filter).await;
        };
        let mut probe = Vec::new();
        if let Some(sandbox) = holds.probe.as_ref() {
            let probe_filter = AgentWorkDiscovery {
                startup: StartupWorkFilter::Probe(sandbox),
                ..filter
            };
            match self.page(worker, scope, now, 1, probe_filter).await {
                Ok(page)
                    if page
                        .iter()
                        .all(|candidate| &candidate.sandbox_id == sandbox) =>
                {
                    probe = page;
                }
                Ok(_) | Err(_) => {
                    tracing::warn!(sandbox_id = %sandbox, "Scoped Agent startup probe unavailable");
                }
            }
        }
        let remaining = limit - probe.len() as u16;
        if remaining > 0 {
            let startup = if holds.excluded.is_empty() {
                StartupWorkFilter::All
            } else {
                StartupWorkFilter::Exclude(&holds.excluded)
            };
            let ordinary_filter = AgentWorkDiscovery { startup, ..filter };
            let ordinary = self
                .page(worker, scope, now, remaining, ordinary_filter)
                .await?;
            probe.extend(ordinary);
        }
        Ok(probe)
    }
}

impl AgentWorker {
    pub(crate) async fn due_work_in(
        &self,
        now: SystemTime,
        limit: u16,
        scope: &WorkScope<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        if limit == 0 || limit > layer2_core::sandbox::store::MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut discovery = self.startup_discovery.lock().await;
        if scope.buckets.is_empty() {
            *discovery = StartupDiscovery::default();
            return Ok(Vec::new());
        }
        discovery.enter(scope);
        let operations = self
            .scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?;
        let holds = match &self.config.ownership {
            Some(coordinator) => coordinator.background_cleanup_holds().await,
            None => Default::default(),
        };
        let cooldowns = self
            .acquisition_backoff
            .cooling(tokio::time::Instant::now());
        let startup_filter = AgentWorkDiscovery {
            receiver_holds: &holds,
            startup: StartupWorkFilter::All,
            acquisition_cooldowns: (!cooldowns.is_empty()).then_some(&cooldowns),
        };
        // Rotate the first lane so single-slot polls also service every kind
        // of work. A larger page reserves one slot for each unvisited lane.
        let mut lanes = DISCOVERY_LANES;
        lanes.rotate_left(discovery.next_lane);
        discovery.next_lane = (discovery.next_lane + 1) % lanes.len();
        let mut due = Vec::with_capacity(usize::from(limit));
        let mut seen = std::collections::BTreeSet::new();
        for (index, lane) in lanes.into_iter().enumerate() {
            let remaining = usize::from(limit) - due.len();
            if remaining == 0 {
                break;
            }
            let reserved = lanes.len() - index - 1;
            let allowance = u16::try_from(remaining.saturating_sub(reserved).max(1))
                .map_err(|_| SandboxStoreError::InvalidPage)?;
            let candidates = match lane {
                DiscoveryLane::Control => {
                    operations
                        .effects
                        .controls
                        .due_control_in(scope, now, allowance, &Default::default())
                        .await?
                }
                DiscoveryLane::Startup => {
                    discovery
                        .startup_page(self, scope, now, allowance, startup_filter)
                        .await?
                }
                DiscoveryLane::Skill => {
                    self.dependencies
                        .store
                        .due_skills_in(scope, now, allowance, &holds)
                        .await?
                }
            };
            if candidates.len() > usize::from(allowance)
                || candidates.iter().any(|candidate| !scope.accepts(candidate))
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Invalid scoped Agent work page",
                ));
            }
            due.extend(
                candidates
                    .into_iter()
                    .filter(|candidate| seen.insert(candidate.id.clone())),
            );
        }
        Ok(due)
    }
}
