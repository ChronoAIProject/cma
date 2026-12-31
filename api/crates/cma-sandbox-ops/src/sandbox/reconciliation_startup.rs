//! Drive retained Sandbox binding recovery through the original scoped custody effects.

use std::{borrow::Cow, future::Future};

use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        store::{Page, PageRequest, ReconciliationSandbox},
        Sandbox, SandboxStoreError,
    },
    sandbox_shard_id,
};
use layer3_adapter::SandboxAdapter;

use super::{
    reconciliation_loss_observation::{
        bound_store_step, same_startup_binding, settle_startup_page, StartupBindingAttempt,
        STORE_STEP,
    },
    reconciliation_loss_rules,
    reconciliation_startup_binding::{
        recover_binding_attempt, BindingStep, ObservedBinding, StartupBindingPort,
    },
    reconciliation_startup_binding_rules::{
        startup_boot_publication, startup_refresh_action, startup_refresh_identity_matches,
        startup_status_ready, Publication, RefreshAction, STARTUP_BINDING_ATTEMPTS,
    },
};
use crate::reconciliation_binding_holds::BindingHolds;

pub const PAGE_SIZE: u16 = 32;

pub type StartupPage = reconciliation_loss_rules::StartupPage<ScopedCursor<String>>;

pub enum CheckpointPosition {
    Beginning,
    After(ScopedCursor<String>),
    Complete,
}

#[async_trait::async_trait]
pub trait StartupCheckpointPort: Send + Sync {
    async fn load(&self, scope: &WorkScope<'_>) -> Result<CheckpointPosition, SandboxStoreError>;

    async fn advance(
        &self,
        scope: &WorkScope<'_>,
        previous: Option<&ScopedCursor<String>>,
        next: Option<&ScopedCursor<String>>,
    ) -> Result<(), SandboxStoreError>;
}

/// The original provider, retained hold set, deployment and scoped custody effects.
pub struct BindingRecovery<'a> {
    pub adapter: &'a dyn SandboxAdapter,
    pub holds: &'a BindingHolds,
    pub deployment_id: &'a str,
    pub port: &'a dyn StartupBindingPort,
}

impl BindingRecovery<'_> {
    // formal: blocked — Await the original membership checkpoint and gated page effects. advance_checkpoint and startup_page_progress supply the cursor and settlement decisions. | reconciliation_loss::startup_checkpoint_records_only_settled_pages_while_current
    pub async fn advance_checkpoint(
        &self,
        scope: &WorkScope<'_>,
        checkpoints: &dyn StartupCheckpointPort,
    ) -> Result<StartupPage, SandboxStoreError> {
        if !self.port.current() {
            return Ok(StartupPage::AuthorityLost);
        }
        let position = bound_store_step(
            STORE_STEP,
            "startup checkpoint read",
            checkpoints.load(scope),
        )
        .await?;
        if !self.port.current() {
            return Ok(StartupPage::AuthorityLost);
        }
        let after = match &position {
            CheckpointPosition::Beginning => None,
            CheckpointPosition::After(cursor) => Some(cursor),
            CheckpointPosition::Complete => return Ok(StartupPage::Settled { next: None }),
        };
        let page = self.recover_page(scope, after).await?;
        if let StartupPage::Settled { next } = &page {
            if !self.port.current() {
                return Ok(StartupPage::AuthorityLost);
            }
            bound_store_step(
                STORE_STEP,
                "startup checkpoint publication",
                checkpoints.advance(scope, after, next.as_ref()),
            )
            .await?;
            if !self.port.current() {
                return Ok(StartupPage::AuthorityLost);
            }
        }
        Ok(page)
    }

    /// Run one bounded page, preserving its cursor on interruption or failure.
    // formal: blocked — Sample current placement and await discovery through settle_startup_page, using WorkScope::accepts_cursor at the supplied cursor. | reconciliation_loss::startup_checkpoint_records_only_settled_pages_while_current
    pub async fn recover_page(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<String>>,
    ) -> Result<StartupPage, SandboxStoreError> {
        if !self.port.current() || after.is_some_and(|after| !scope.accepts_cursor(after)) {
            return Ok(StartupPage::AuthorityLost);
        }
        let request = ScopedCursor {
            placement_revision: scope.placement_revision,
            after: PageRequest::new(PAGE_SIZE, after.map(|after| after.after.clone()))?,
        };
        self.settle_discovered_page(scope, &request.after, self.port.discover(scope, &request))
            .await
    }

    // formal: no decision — Bind the original adapter, hold set and candidate effect to the shared page driver.
    pub async fn settle_discovered_page(
        &self,
        scope: &WorkScope<'_>,
        request: &PageRequest,
        discover: impl Future<Output = Result<Page<Sandbox>, SandboxStoreError>>,
    ) -> Result<StartupPage, SandboxStoreError> {
        settle_startup_page(self.adapter, self.holds, scope, request, discover, self).await
    }

    // formal: blocked — Read the original Sandbox under current placement and call startup_refresh_identity_matches, same_startup_binding and startup_refresh_action before retrying or settling the hold. | reconciliation_loss::startup_refresh_requires_progress_after_publication_conflicts
    pub async fn recover_candidate(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        let mut hold = None;
        let mut candidate = Cow::Borrowed(sandbox);
        let mut revision_churn = false;
        for attempt in 1..=STARTUP_BINDING_ATTEMPTS {
            let step: futures_util::future::BoxFuture<'_, _> = Box::pin(recover_binding_attempt(
                self.adapter,
                self.holds,
                self.deployment_id,
                scope,
                self.port,
                &candidate,
                &mut hold,
            ));
            match step.await? {
                BindingStep::Settled => return Ok(true),
                BindingStep::AuthorityLost => return Ok(false),
                BindingStep::RevisionConflict { from_publication } => {
                    if !self.port.current() {
                        return Ok(false);
                    }
                    let previous_revision = candidate.revision;
                    let ReconciliationSandbox::Present(row) = bound_store_step(
                        STORE_STEP,
                        "startup binding refresh read",
                        self.port.durable_binding(&sandbox.id),
                    )
                    .await?
                    else {
                        if let Some(hold) = hold.take() {
                            hold.complete();
                        }
                        return Ok(true);
                    };
                    if !self.port.current() {
                        return Ok(false);
                    }
                    if !startup_refresh_identity_matches(sandbox.id.as_str(), row.id.as_str()) {
                        return Err(refresh_scope_error());
                    }
                    let shard = sandbox_shard_id(row.id.as_str());
                    if !scope.accepts_placement(scope.placement_revision, shard, shard) {
                        return Err(refresh_scope_error());
                    }
                    row.validate()
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    if let Some(hold) = &hold {
                        hold.observe(&row, &[]);
                    }
                    match startup_refresh_action(
                        from_publication,
                        same_startup_binding(sandbox, &row),
                        previous_revision,
                        row.revision,
                        attempt,
                    ) {
                        RefreshAction::Retry => candidate = Cow::Owned(*row),
                        RefreshAction::Raced => break,
                        RefreshAction::RevisionChurn => {
                            revision_churn = true;
                            break;
                        }
                    }
                }
            }
        }
        if let Some(hold) = hold.take() {
            if revision_churn {
                hold.revision_raced();
            } else {
                hold.raced();
            }
        }
        Ok(true)
    }
}

// formal: no decision — Construct the original invalid-scope error.
fn refresh_scope_error() -> SandboxStoreError {
    SandboxStoreError::Corrupt(
        "startup binding refresh disagrees with its current shard scope".into(),
    )
}

#[async_trait::async_trait]
impl StartupBindingAttempt for BindingRecovery<'_> {
    // formal: no decision — Forward the current placement observation.
    fn current(&self) -> bool {
        self.port.current()
    }

    // formal: no decision — Pass the original scope and row to scoped candidate recovery.
    async fn recover(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        self.recover_candidate(scope, sandbox).await
    }
}

/// Apply the observed status to the exact fenced row and its original timestamp.
// formal: blocked — Render the observed external clock and validate the model transition. startup_status_ready and startup_boot_publication choose the readiness and publication outcomes. | reconciliation_loss::startup_publication_preserves_readiness_and_the_original_boot
pub fn apply_startup_status(
    observation: ObservedBinding<'_>,
) -> Result<(Publication, Sandbox), SandboxStoreError> {
    let sandbox = observation.sandbox;
    let mut next = sandbox.clone();
    if !startup_status_ready(
        sandbox.status,
        observation.status.installation_ready,
        observation.status.credential_ready,
    ) {
        return Ok((Publication::Superseded, next));
    }
    if !sandbox
        .runtime_process_matches(observation.status)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
    {
        return Ok((Publication::Superseded, next));
    }
    let runtime = sandbox
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    next.record_runtime_boot(
        runtime,
        observation.status,
        layer2_core::rfc3339_at(observation.observed_at),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok((startup_boot_publication(runtime.boot_id.as_deref()), next))
}
