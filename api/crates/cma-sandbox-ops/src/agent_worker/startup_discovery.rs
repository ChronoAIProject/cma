//! Observe scoped work from the original Store in its three-lane order.

use std::{collections::BTreeSet, future::Future, time::SystemTime};

use layer2_core::{
    agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope},
    sandbox::store::{AgentWorkDiscovery, AgentWorkerStore, SandboxStoreError, StartupWorkFilter},
    AgentId,
};

use super::{startup_discovery_rules::*, startup_holds::Discovery};

#[derive(Default)]
pub struct StartupDiscovery {
    placement: Option<(String, u32, u64)>,
    after: Option<ScopedCursor<(String, AgentId)>>,
    next_lane: usize,
}

impl StartupDiscovery {
    // formal: blocked — Preserve the current cursor and lane only while the original scope is current. | owned placement and Store cursor | startup_discovery_scope_present and startup_discovery_scope | startup_discovery::keeps_scope_cursor_and_lane_order
    pub fn enter(&mut self, scope: &WorkScope<'_>) -> bool {
        if !startup_discovery_scope_present(scope.buckets) {
            *self = Self::default();
            return false;
        }
        if !startup_discovery_scope(
            self.placement
                .as_ref()
                .map(|(member, protocol, revision)| (member.as_str(), *protocol, *revision)),
            (
                scope.member_instance_id,
                scope.protocol,
                scope.placement_revision,
            ),
        ) {
            *self = Self {
                placement: Some((
                    scope.member_instance_id.into(),
                    scope.protocol,
                    scope.placement_revision,
                )),
                ..Self::default()
            }
        }
        true
    }

    // formal: blocked — Request an ordinary or directed page with its original cursor, then verify placement and advancement over all rows. | Store and opaque scoped candidates | startup_discovery_ordinary_cursor and startup_discovery_page_and_cursor | startup_discovery::keeps_scope_cursor_and_lane_order
    async fn page(
        &mut self,
        store: &dyn AgentWorkerStore,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let ordinary = startup_discovery_ordinary_cursor(matches!(
            filter.startup,
            StartupWorkFilter::Probe(_)
        ));
        let after = if ordinary { self.after.as_ref() } else { None };
        let page = store.due_in(scope, now, after, limit, filter).await?;
        let placed: Vec<_> = page
            .candidates
            .iter()
            .map(|row| scope.accepts(row))
            .collect();
        if !startup_discovery_page_and_cursor(
            &placed,
            limit,
            scope.placement_revision,
            after.map(|row| (row.after.0.as_bytes(), row.after.1.as_str().as_bytes())),
            page.next.as_ref().map(|row| {
                (
                    row.placement_revision,
                    row.after.0.as_bytes(),
                    row.after.1.as_str().as_bytes(),
                )
            }),
        ) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Invalid scoped Agent startup page",
            ));
        }
        if ordinary {
            self.after = page.next;
        }
        Ok(page.candidates)
    }

    // formal: blocked — Read the selected probe and then the ordinary remaining page, preserving the original independent cursor. | Store and hold discovery futures | startup_discovery_probe and startup_discovery_remaining | startup_discovery::keeps_probe_and_ordinary_cursor_distinct
    async fn startup_page(
        &mut self,
        store: &dyn AgentWorkerStore,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
        holds: Option<Discovery>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let Some(holds) = holds else {
            return self.page(store, scope, now, limit, filter).await;
        };
        let mut probe = Vec::new();
        if let Some(sandbox) = holds.probe.as_ref() {
            let probe_filter = AgentWorkDiscovery {
                startup: StartupWorkFilter::Probe(sandbox),
                ..filter
            };
            match self.page(store, scope, now, 1, probe_filter).await {
                Ok(page)
                    if startup_discovery_probe(
                        &page
                            .iter()
                            .map(|candidate| candidate.sandbox_id.as_str())
                            .collect::<Vec<_>>(),
                        sandbox.as_str(),
                    ) =>
                {
                    probe = page
                }
                Ok(_) | Err(_) => {
                    tracing::warn!(sandbox_id = %sandbox, "Scoped Agent startup probe unavailable");
                }
            }
        }
        let remaining = startup_discovery_remaining(limit, probe.len());
        if remaining > 0 {
            let startup = if holds.excluded.is_empty() {
                StartupWorkFilter::All
            } else {
                StartupWorkFilter::Exclude(&holds.excluded)
            };
            let ordinary_filter = AgentWorkDiscovery { startup, ..filter };
            probe.extend(
                self.page(store, scope, now, remaining, ordinary_filter)
                    .await?,
            );
        }
        Ok(probe)
    }

    // formal: blocked — Read each lane once starting at the recorded rotation, advancing before awaiting the selected port. | Store futures and startup hold observation | startup_discovery_lane and startup_discovery_page | startup_discovery::keeps_scope_cursor_and_lane_order
    pub async fn due_page_in<Read, Holds>(
        &mut self,
        store: &dyn AgentWorkerStore,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        startup_filter: AgentWorkDiscovery<'_>,
        receiver_holds: &BTreeSet<AgentId>,
        read_control: Read,
        holds: Holds,
    ) -> Result<(Vec<ScopedCandidate<AgentId>>, bool), SandboxStoreError>
    where
        Read: Future<Output = Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError>>,
        Holds: Future<Output = Option<Discovery>>,
    {
        // Each lane is visited at most once. Keep an unpolled port until its lane.
        let mut read_control = Some(read_control);
        let mut holds = Some(holds);
        let first = self.next_lane;
        for index in first..first + 3 {
            let (lane, next, continuation) = startup_discovery_lane(index);
            self.next_lane = next;
            let candidates = match lane {
                AgentDiscoveryLane::Control => {
                    read_control
                        .take()
                        .expect("one control lane per sweep")
                        .await?
                }
                AgentDiscoveryLane::Startup => {
                    self.startup_page(
                        store,
                        scope,
                        now,
                        limit,
                        startup_filter,
                        holds.take().expect("one startup lane per sweep").await,
                    )
                    .await?
                }
                AgentDiscoveryLane::Skill => {
                    store
                        .due_skills_in(scope, now, limit, receiver_holds)
                        .await?
                }
            };
            let placed: Vec<_> = candidates
                .iter()
                .map(|candidate| scope.accepts(candidate))
                .collect();
            if !startup_discovery_page(&placed, limit) {
                return Err(SandboxStoreError::InvalidTransaction(
                    "Invalid scoped Agent work page",
                ));
            }
            if !candidates.is_empty() {
                return Ok((candidates, continuation));
            }
        }
        Ok((Vec::new(), false))
    }
}
