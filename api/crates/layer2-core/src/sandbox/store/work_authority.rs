//! Captured ordinary-work authority shared by renewal and publication adapters.

use cma_sandbox_domain::work_lease_authority::{
    resolve_work_lease_lock, resolve_work_lease_read, validate_work_chain, work_deadline_is_live,
    work_lease_grant_accepted, work_parent_matches, work_renewal_uses_request_window,
    WorkParentIdentity,
};
use std::future::Future;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

use tokio::time::Instant;

use super::{SandboxStoreError, WorkLeaseGrant, WORK_LEASE_SECONDS, WORK_RENEW_SECONDS};
use crate::sandbox::{Sandbox, Workspace};

#[derive(Clone)]
pub enum ClaimedWork {
    Sandbox(Box<Sandbox>),
    Workspace(Box<Workspace>),
}

#[derive(Debug)]
pub enum WorkAuthorityFailure {
    Authority(SandboxStoreError),
    RenewalTimeout,
    RenewalRefused,
    Renewal(SandboxStoreError),
    InvalidGrant(SandboxStoreError),
    Execution(SandboxStoreError),
}

impl WorkAuthorityFailure {
    pub fn into_store_error(self) -> SandboxStoreError {
        match self {
            Self::Authority(error)
            | Self::Renewal(error)
            | Self::InvalidGrant(error)
            | Self::Execution(error) => error,
            Self::RenewalTimeout | Self::RenewalRefused => SandboxStoreError::Conflict,
        }
    }
}

/// The identity is immutable, even when an operation loads a newer revision.
/// Nested Workspace execution also retains the originating Sandbox authority.
#[derive(Clone)]
pub struct WorkAuthority {
    claimed: ClaimedWork,
    parent: Option<Box<Sandbox>>,
    validity: Arc<Validity>,
}

struct Validity {
    until: Mutex<Instant>,
    closed: AtomicBool,
}

tokio::task_local! { static CURRENT: Vec<WorkAuthority>; }

impl WorkAuthority {
    pub fn new(claimed: ClaimedWork, request_start: Instant) -> Self {
        Self {
            claimed,
            parent: None,
            validity: Arc::new(Validity {
                until: Mutex::new(request_start + Duration::from_secs(WORK_LEASE_SECONDS)),
                closed: AtomicBool::new(false),
            }),
        }
    }

    // formal: no decision — Forward the claimed Workspace coordinates and the actual parent to cma_sandbox_domain::work_lease_authority::work_parent_matches. Case work_authority_binds_only_the_exact_workspace_parent
    pub fn with_parent(mut self, parent: Sandbox) -> Result<Self, SandboxStoreError> {
        let workspace_parent = match &self.claimed {
            ClaimedWork::Workspace(row) => Some(WorkParentIdentity {
                sandbox_id: row.sandbox_id.as_str(),
                owner: row.owner.as_str(),
            }),
            ClaimedWork::Sandbox(_) => None,
        };
        let observed = WorkParentIdentity {
            sandbox_id: parent.id.as_str(),
            owner: parent.owner.as_str(),
        };
        if !work_parent_matches(workspace_parent, observed) {
            return Err(SandboxStoreError::Conflict);
        }
        self.parent = Some(Box::new(parent));
        Ok(self)
    }

    pub fn parent(&self) -> Option<&Sandbox> {
        self.parent.as_deref()
    }

    pub fn claimed(&self) -> &ClaimedWork {
        &self.claimed
    }

    // formal: no decision — Read the stored deadline through cma_sandbox_domain::work_lease_authority::resolve_work_lease_lock and pass the closed flag and sampled remaining time to cma_sandbox_domain::work_lease_authority::work_deadline_is_live. Case deadline_refuses_closed_live_scope_and_a_poisoned_lock
    pub fn deadline(&self) -> Result<Instant, SandboxStoreError> {
        let until =
            *resolve_work_lease_lock(self.validity.until.lock(), SandboxStoreError::Conflict)?;
        let closed = self.validity.closed.load(Ordering::Acquire);
        let remaining_ns = until.saturating_duration_since(Instant::now()).as_nanos();
        if !work_deadline_is_live(closed, remaining_ns) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(until)
    }

    // formal: no decision — Forward the original task-local chain and each actual deadline check to cma_sandbox_domain::work_lease_authority::validate_work_chain. Case current_work_chain_refuses_an_expired_ancestor_with_a_live_child
    pub fn current() -> Result<Vec<Self>, SandboxStoreError> {
        validate_work_chain(CURRENT.try_with(Clone::clone).ok(), |chain, index| {
            chain[index].deadline().map(|_| ())
        })
        .map_err(|(_, error)| error)
    }

    pub fn active() -> bool {
        CURRENT.try_with(|chain| !chain.is_empty()).unwrap_or(false)
    }

    // formal: no decision — Check the existing deadline and pass the exact request-start grant and remaining time to cma_sandbox_domain::work_lease_authority::work_lease_grant_accepted before storing that deadline through cma_sandbox_domain::work_lease_authority::resolve_work_lease_lock. Cases deadline_refuses_closed_live_scope_and_a_poisoned_lock and request_start_bounds_even_a_successful_delayed_receipt
    fn accept(&self, start: Instant, grant: WorkLeaseGrant) -> Result<(), SandboxStoreError> {
        self.deadline()?;
        let until = start + grant.valid_for;
        let remaining_ns = until.saturating_duration_since(Instant::now()).as_nanos();
        if !work_lease_grant_accepted(grant.valid_for.as_nanos(), remaining_ns) {
            return Err(SandboxStoreError::Conflict);
        }
        *resolve_work_lease_lock(self.validity.until.lock(), SandboxStoreError::Conflict)? = until;
        Ok(())
    }

    // formal: blocked — Renew under the earlier of the existing deadline and the request window. | Tokio timer and Store future | work_renewal_uses_request_window chooses the cutoff; resolve_work_lease_read preserves every outcome before accepting the grant. | renewal_uncertainty_drops_pending_work_within_bounded_call
    async fn heartbeat<R, F>(&self, renew: &mut R) -> Result<Instant, WorkAuthorityFailure>
    where
        R: FnMut() -> F,
        F: Future<Output = Result<Option<WorkLeaseGrant>, SandboxStoreError>>,
    {
        let start = Instant::now();
        let deadline = self.deadline().map_err(WorkAuthorityFailure::Authority)?;
        let next = start + Duration::from_secs(WORK_RENEW_SECONDS);
        let limit = if work_renewal_uses_request_window(
            deadline.saturating_duration_since(start).as_nanos(),
        ) {
            next
        } else {
            deadline
        };
        let observed = tokio::time::timeout_at(limit, renew())
            .await
            .ok()
            .map(|result| result.map_err(WorkAuthorityFailure::Renewal));
        let grant = resolve_work_lease_read(
            observed,
            WorkAuthorityFailure::RenewalTimeout,
            WorkAuthorityFailure::RenewalRefused,
        )?;
        self.accept(start, grant)
            .map_err(WorkAuthorityFailure::InvalidGrant)?;
        Ok(next)
    }

    /// The effect future is never polled before an immediate renewal succeeds.
    /// A slow effect cannot suppress heartbeat polling. Dropping this scope
    /// cancels local work; it does not claim that remote effects were cancelled.
    pub async fn run<T, W, R, F>(&self, work: W, renew: R) -> Result<T, SandboxStoreError>
    where
        W: Future<Output = Result<T, SandboxStoreError>>,
        R: FnMut() -> F,
        F: Future<Output = Result<Option<WorkLeaseGrant>, SandboxStoreError>>,
    {
        self.run_observed(work, renew)
            .await
            .map_err(WorkAuthorityFailure::into_store_error)
    }

    // formal: blocked — Start with a successful renewal, then arbitrate expiry before renewal before work. | Tokio task-local scope, biased selects and async Store/work | An already-ready expiry wins both selects. A due renewal is tried before work, but pending renewal lets row-locked work proceed. | renewed_work_bias_prefers_expiry_then_renewal_then_work
    pub async fn run_observed<T, W, R, F>(
        &self,
        work: W,
        mut renew: R,
    ) -> Result<T, WorkAuthorityFailure>
    where
        W: Future<Output = Result<T, SandboxStoreError>>,
        R: FnMut() -> F,
        F: Future<Output = Result<Option<WorkLeaseGrant>, SandboxStoreError>>,
    {
        let mut chain = Self::current().map_err(WorkAuthorityFailure::Authority)?;
        chain.push(self.clone());
        let _closed = CloseOnDrop(Arc::clone(&self.validity));
        CURRENT.scope(chain, async {
            let mut next = self.heartbeat(&mut renew).await?;
            tokio::pin!(work);
            loop {
                let deadline = self.deadline().map_err(WorkAuthorityFailure::Authority)?;
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => {
                        return Err(WorkAuthorityFailure::Authority(SandboxStoreError::Conflict));
                    }
                    _ = tokio::time::sleep_until(next) => {
                        // Publication and renewal can contend on the same row.
                        // Let work holding that row proceed under the current grant.
                        tokio::select! {
                            biased;
                            _ = tokio::time::sleep_until(deadline) => {
                                return Err(WorkAuthorityFailure::Authority(SandboxStoreError::Conflict));
                            }
                            renewal = self.heartbeat(&mut renew) => next = renewal?,
                            result = &mut work => return result.map_err(WorkAuthorityFailure::Execution),
                        }
                    }
                    result = &mut work => return result.map_err(WorkAuthorityFailure::Execution),
                }
            }
        }).await
    }
}

struct CloseOnDrop(Arc<Validity>);
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
