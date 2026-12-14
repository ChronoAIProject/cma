use serde::{Deserialize, Serialize};

use super::{HoldAction, HoldIntent, HoldResult};
use crate::sandbox::{Sandbox, SandboxStatus};

/// The lifecycle consumer's durable decision. It shares a Sandbox revision
/// with admitted effects, while the producer retains its own delivery state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleFinancialHold {
    intent: HoldIntent,
}

impl Sandbox {
    pub fn has_financial_hold(&self) -> bool {
        self.lifecycle
            .financial_hold
            .as_deref()
            .is_some_and(|hold| hold.intent.owner == self.owner && hold.restricted())
    }
}

impl LifecycleFinancialHold {
    /// Evaluate the next delivery against the Sandbox revision it can change.
    /// A replay can succeed after the original CAS advanced that revision.
    pub fn reconcile(
        sandbox: &Sandbox,
        intent: HoldIntent,
        now_ms: u64,
    ) -> Result<Self, HoldResult> {
        let Some(action) = intent.identity().map(|identity| identity.action) else {
            return Err(HoldResult::Superseded);
        };
        if !intent.matches_target(sandbox)
            || matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            )
        {
            return Err(HoldResult::Superseded);
        }
        let current = sandbox
            .lifecycle
            .financial_hold
            .as_deref()
            .filter(|current| {
                current.intent.owner == intent.owner
                    && current.intent.runtime_generation == intent.runtime_generation
            });
        let previous = current.map(|current| &current.intent);
        if let Some(previous) = previous {
            if previous.account_ref != intent.account_ref
                || previous.standing_revision > intent.standing_revision
            {
                return Err(HoldResult::Superseded);
            }
            if previous.standing_revision == intent.standing_revision {
                if previous.policy_version != intent.policy_version
                    || !same_revision_compatible(previous, &intent, action)
                {
                    return Err(HoldResult::Superseded);
                }
                if previous.identity() == intent.identity()
                    && previous.valid_until_ms >= intent.valid_until_ms
                    && (action != HoldAction::Clear || now_ms < previous.valid_until_ms)
                {
                    return Err(HoldResult::AlreadyApplied);
                }
            }
        }
        if sandbox.revision != intent.expected_sandbox_revision {
            return Err(HoldResult::Superseded);
        }
        match action {
            HoldAction::Clear if now_ms >= intent.valid_until_ms => {
                return Err(HoldResult::Superseded);
            }
            HoldAction::ExpireLease(deadline)
                if now_ms < deadline
                    || previous.is_none_or(|previous| {
                        previous.standing_revision != intent.standing_revision
                            || previous.valid_until_ms != deadline
                            || previous.identity().map(|identity| identity.action)
                                != Some(HoldAction::Clear)
                    }) =>
            {
                return Err(HoldResult::Superseded);
            }
            _ => {}
        }
        Ok(Self { intent })
    }

    pub fn intent(&self) -> &HoldIntent {
        &self.intent
    }

    pub fn restricted(&self) -> bool {
        self.intent
            .identity()
            .is_none_or(|identity| identity.action != HoldAction::Clear)
    }

    pub fn blocks_spending_at(&self, now_ms: u64) -> bool {
        self.restricted() || now_ms >= self.intent.valid_until_ms
    }

    /// Rebind a timer to the current Sandbox revision only while the exact
    /// admitted lease still authorizes its expiry.
    pub fn rebase_expiry(
        &self,
        sandbox: &Sandbox,
        pending: &HoldIntent,
        now_ms: u64,
    ) -> Option<HoldIntent> {
        let mut expiry = self.intent.expired_lease(now_ms)?;
        expiry.expected_sandbox_revision = pending.expected_sandbox_revision;
        if !expiry.matches_target(sandbox) || &expiry != pending {
            return None;
        }
        expiry.expected_sandbox_revision = sandbox.revision;
        Some(expiry)
    }
}

fn same_revision_compatible(
    previous: &HoldIntent,
    incoming: &HoldIntent,
    action: HoldAction,
) -> bool {
    match (previous.identity().map(|identity| identity.action), action) {
        (Some(HoldAction::Clear | HoldAction::ExpireLease(_)), HoldAction::Clear) => {
            previous.identity() == incoming.identity()
                || incoming.valid_until_ms > previous.valid_until_ms
        }
        (Some(HoldAction::Clear), HoldAction::ExpireLease(deadline)) => {
            previous.valid_until_ms == deadline
        }
        _ => previous.identity() == incoming.identity() && previous.reason == incoming.reason,
    }
}
