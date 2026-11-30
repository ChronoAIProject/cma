use std::sync::Mutex;

use layer2_core::sandbox::store::{
    ClaimedWork, SandboxStoreError, SandboxTransaction, SandboxTransactionError, WorkAuthority,
};
use layer2_core::sandbox::{SandboxEventKind, SandboxStatus, SandboxWorkStep};
use layer2_core::SandboxId;

use crate::store::transaction_terminal::GuardedTerminal as _;

// Exhaust the pinned worker's three publication attempts on its first matching lease.
const ABORTS: u8 = 3;
static BUDGET: Mutex<Option<AbortBudget>> = Mutex::new(None);

pub(super) async fn abort_installing(
    session: &mut mongodb::ClientSession,
    transaction: &SandboxTransaction,
) -> Result<(), SandboxTransactionError> {
    let SandboxTransaction::SaveSandboxAndAppend {
        sandbox,
        expected_revision,
        event:
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Installing,
            },
        ..
    } = transaction
    else {
        return Ok(());
    };
    let owner = std::env::var("CHRONO_LANE_FAULT_4652_OWNER").ok();
    let name = std::env::var("CHRONO_LANE_FAULT_4652_NAME").ok();
    if !is_fixture(
        owner.as_deref(),
        name.as_deref(),
        sandbox.owner.as_str(),
        &sandbox.name,
    ) {
        return Ok(());
    }
    let Some(binding) = sandbox.runtime.as_ref() else {
        return Ok(());
    };
    let authority = WorkAuthority::current()?;
    let Some(lease) = authority
        .iter()
        .find_map(|authority| match authority.claimed() {
            ClaimedWork::Sandbox(claimed)
                if claimed.id == sandbox.id
                    && claimed.status == SandboxStatus::Provisioning
                    && claimed.work.step == SandboxWorkStep::ProvisionRuntime =>
            {
                claimed.work.lease.as_ref()
            }
            _ => None,
        })
    else {
        return Ok(());
    };
    let Some(ordinal) = take_abort(&BUDGET, &sandbox.id, lease.fence) else {
        return Ok(());
    };

    // Both writes have executed in this transaction. Abort before commit is sent.
    session
        .abort_guarded()
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    tracing::info!(
        sandbox_id = %sandbox.id,
        expected_revision,
        holder = %lease.holder,
        fence = lease.fence,
        runtime_id = %binding.runtime_id,
        runtime_generation = ?binding.provision_generation,
        ordinal,
        "lane #4652 Installing publication aborted before commit"
    );
    Err(SandboxTransactionError::Aborted(
        "lane #4652 aborted Installing publication before commit".into(),
    ))
}

fn is_fixture(
    armed_owner: Option<&str>,
    armed_name: Option<&str>,
    owner: &str,
    name: &str,
) -> bool {
    !owner.is_empty()
        && armed_owner == Some(owner)
        && name.starts_with("lane-fault-4652-")
        && armed_name == Some(name)
}

struct AbortBudget {
    sandbox_id: SandboxId,
    fence: u64,
    issued: u8,
}

fn take_abort(
    budget: &Mutex<Option<AbortBudget>>,
    sandbox_id: &SandboxId,
    fence: u64,
) -> Option<u8> {
    let mut budget = budget.lock().ok()?;
    let first = budget.get_or_insert_with(|| AbortBudget {
        sandbox_id: sandbox_id.clone(),
        fence,
        issued: 0,
    });
    if &first.sandbox_id != sandbox_id || first.fence != fence || first.issued == ABORTS {
        return None;
    }
    first.issued += 1;
    Some(first.issued)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_fault_4652_matches_only_the_explicit_owner_and_fixture_name() {
        let name = "lane-fault-4652-fixture";
        assert!(is_fixture(Some("owner"), Some(name), "owner", name));
        assert!(!is_fixture(None, Some(name), "owner", name));
        assert!(!is_fixture(Some("owner"), None, "owner", name));
        assert!(!is_fixture(Some("owner"), Some(name), "other", name));
        assert!(!is_fixture(
            Some("owner"),
            Some(name),
            "owner",
            "lane-fault-4652-other"
        ));
        assert!(!is_fixture(
            Some("owner"),
            Some("ordinary"),
            "owner",
            "ordinary"
        ));
    }

    #[test]
    fn lane_fault_4652_exhausts_one_claim_then_leaves_the_successor_clear() {
        let budget = Mutex::new(None);
        let sandbox = SandboxId("sbx_fixture".into());
        let other = SandboxId("sbx_other".into());
        assert_eq!(take_abort(&budget, &sandbox, 4), Some(1));
        assert_eq!(take_abort(&budget, &other, 4), None);
        assert_eq!(take_abort(&budget, &sandbox, 5), None);
        assert_eq!(take_abort(&budget, &sandbox, 4), Some(2));
        assert_eq!(take_abort(&budget, &sandbox, 4), Some(3));
        assert_eq!(take_abort(&budget, &sandbox, 4), None);
        assert_eq!(take_abort(&budget, &sandbox, 5), None);
    }
}
