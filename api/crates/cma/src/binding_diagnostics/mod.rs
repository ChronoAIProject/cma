//! Bounded read-time observations; peer requests never admit runtime work.
mod authentication;
mod transport;

use cma_gateway::binding_diagnostics::{bound_reports, MAX_REPORT_BYTES as MAX_BODY};
use futures_util::{stream, StreamExt};
use layer2_core::{
    agent_ownership::{Member, PROTOCOL_VERSION},
    binding_diagnostics::{
        BindingDiagnosticsError, BindingHoldOverview, BindingHoldReport, BindingHoldSample,
        BindingHoldSource, MAX_REPORTERS,
    },
    SandboxId, SubjectId,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;

pub(crate) const PATH: &str = "/internal/agent-manager/v1/binding-holds";
const BUDGET: Duration = Duration::from_secs(5);
const READERS: usize = 8;
// Reserve two individual samples for incoming peers. Together with those,
// public collections can retain at most two full reporter sets.
const SAMPLES: usize = 2 * MAX_REPORTERS - 2;

pub(crate) trait LocalSource: Send + Sync {
    fn sample(&self) -> BindingHoldSample;
}

pub(crate) struct MemberPage {
    pub members: Vec<Member>,
    pub truncated: bool,
}

#[async_trait::async_trait]
pub(crate) trait MembershipSource: Send + Sync {
    async fn list(&self) -> Result<MemberPage, BindingDiagnosticsError>;
    async fn check(&self, sender: &str, recipient: &str) -> Result<(), BindingDiagnosticsError>;
    async fn current_owners(
        &self,
        ids: &[SandboxId],
    ) -> Result<BTreeMap<SandboxId, SubjectId>, BindingDiagnosticsError>;
}

pub(crate) struct BindingDiagnostics {
    instance: String,
    ready: Box<dyn Fn() -> bool + Send + Sync>,
    membership: Arc<dyn MembershipSource>,
    local: Arc<dyn LocalSource>,
    authentication: authentication::Authentication,
    client: reqwest::Client,
    slots: Semaphore,
    readers: Semaphore,
    samples: Semaphore,
    waiters: Semaphore,
    peer_slots: Semaphore,
}

impl BindingDiagnostics {
    pub(crate) fn new(
        manager: Arc<crate::agent_manager::AgentManager>,
        membership: Arc<dyn MembershipSource>,
        local: Arc<dyn LocalSource>,
        key: ring::hmac::Key,
    ) -> Result<Arc<Self>, String> {
        Self::assemble(
            manager.coordinator.instance_id.clone(),
            Box::new(move || manager.is_ready()),
            membership,
            local,
            key,
        )
    }

    fn assemble(
        instance: String,
        ready: Box<dyn Fn() -> bool + Send + Sync>,
        membership: Arc<dyn MembershipSource>,
        local: Arc<dyn LocalSource>,
        key: ring::hmac::Key,
    ) -> Result<Arc<Self>, String> {
        if !valid_text(&instance, 128) {
            return Err("binding observation instance is invalid".into());
        }
        Ok(Arc::new(Self {
            instance,
            ready,
            membership,
            local,
            authentication: authentication::Authentication::new(key),
            client: transport::client()?,
            slots: Semaphore::new(2),
            readers: Semaphore::new(READERS),
            samples: Semaphore::new(SAMPLES),
            waiters: Semaphore::new(128),
            peer_slots: Semaphore::new(4),
        }))
    }

    pub(crate) fn router(self: &Arc<Self>) -> axum::Router {
        axum::Router::new()
            .route(PATH, axum::routing::get(transport::serve))
            .with_state(self.clone())
    }

    async fn collect(
        &self,
        principal: &SubjectId,
    ) -> Result<BindingHoldOverview, BindingDiagnosticsError> {
        // Leave a bounded final interval for current owner checks and projection.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        let mut page = self.membership.list().await?;
        if page.members.len() > MAX_REPORTERS {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        let _samples = self
            .samples
            .acquire_many(page.members.len() as u32)
            .await
            .map_err(|_| BindingDiagnosticsError::Unavailable)?;
        let ids: BTreeSet<_> = page
            .members
            .iter()
            .map(|member| &member.instance_id)
            .collect();
        if ids.len() != page.members.len() {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        self.membership
            .check(&self.instance, &self.instance)
            .await?;
        let registered_reporters = page.members.len();
        let mut observations = stream::iter(page.members.drain(..).enumerate().map(
            |(index, member)| async move {
                let result = tokio::time::timeout_at(deadline, async {
                    if member.draining
                        || member.protocol != PROTOCOL_VERSION
                        || !valid_text(&member.instance_id, 128)
                    {
                        return Err(());
                    }
                    let sample = if member.instance_id == self.instance {
                        let sample = self.local.sample();
                        valid_sample(&sample)?;
                        sample
                    } else {
                        transport::read(self, &member, principal.as_str()).await?
                    };
                    self.membership
                        .check(&self.instance, &member.instance_id)
                        .await
                        .map_err(|_| ())?;
                    Ok(BindingHoldReport {
                        reporter: format!("reporter-{}", index + 1),
                        sample,
                    })
                })
                .await;
                result.ok().and_then(Result::ok)
            },
        ))
        .buffer_unordered(4);
        let mut reports = Vec::new();
        while let Some(report) = observations.next().await {
            if let Some(report) = report {
                reports.push(report);
            }
        }
        if !(self.ready)() {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        let ids: Vec<_> = reports
            .iter()
            .flat_map(|report| &report.sample.holds)
            .map(|hold| hold.sandbox_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let owners = self.membership.current_owners(&ids).await?;
        for report in &mut reports {
            let previous = report.sample.holds.len();
            report
                .sample
                .holds
                .retain(|hold| owners.get(&hold.sandbox_id) == Some(&hold.owner));
            report.sample.truncated |= previous != report.sample.holds.len();
        }
        if !(self.ready)() {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        self.membership
            .check(&self.instance, &self.instance)
            .await?;
        reports.sort_by(|left, right| left.reporter.cmp(&right.reporter));
        bound_reports(&mut reports)?;
        let observed_sandboxes = reports
            .iter()
            .flat_map(|report| &report.sample.holds)
            .map(|hold| &hold.sandbox_id)
            .collect::<BTreeSet<_>>()
            .len();
        let overview = BindingHoldOverview {
            observed_at: layer2_core::now_rfc3339(),
            observed_sandboxes,
            registered_reporters,
            unavailable_reporters: registered_reporters.saturating_sub(reports.len()),
            truncated: page.truncated || reports.iter().any(|report| report.sample.truncated),
            reports,
        };
        if serde_json::to_vec(&overview)
            .map_err(|_| BindingDiagnosticsError::Unavailable)?
            .len()
            > MAX_BODY
        {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        Ok(overview)
    }
}

#[async_trait::async_trait]
impl BindingHoldSource for BindingDiagnostics {
    async fn observe(
        &self,
        principal: &SubjectId,
    ) -> Result<BindingHoldOverview, BindingDiagnosticsError> {
        if !(self.ready)() || !valid_text(principal.as_str(), 512) {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        let waiting = self
            .waiters
            .try_acquire()
            .map_err(|_| BindingDiagnosticsError::Unavailable)?;
        tokio::time::timeout(BUDGET, async {
            let _reader = self
                .readers
                .acquire()
                .await
                .map_err(|_| BindingDiagnosticsError::Unavailable)?;
            drop(waiting);
            if !(self.ready)() {
                return Err(BindingDiagnosticsError::Unavailable);
            }
            self.collect(principal).await
        })
        .await
        .map_err(|_| BindingDiagnosticsError::Unavailable)?
    }
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn valid_sample(sample: &BindingHoldSample) -> Result<(), ()> {
    cma_gateway::binding_diagnostics::validate_sample(sample, || authentication::now_ms().ok())
        .map_err(|_| ())
}

#[cfg(test)]
mod tests;
