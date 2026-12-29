use super::*;
use cma_runtime_wire::wire::v4::MutationRefusal;
use std::path::Path;

pub(crate) async fn run(directory: &Path) -> Result<()> {
    let config = RuntimeConfig::from_values(std::collections::BTreeMap::from([
        ("CHRONO_SANDBOX_ID".into(), "ledger-storage-probe".into()),
        (
            "HOME".into(),
            directory.with_extension("home").to_string_lossy().into(),
        ),
        (
            "CHRONO_RUNTIME_STATE_ROOT".into(),
            directory.to_string_lossy().into(),
        ),
    ]))
    .map_err(|_| invalid())?;
    let expected = MutationOutcome::Completed {
        receipt: serde_json::json!({"workspace_id":"probe-workspace"}),
    };
    let ledger = Ledger::open(directory.to_owned(), config.clone(), true, 16_384).await?;
    let workspace = MutationScope::Workspace {
        workspace: "probe-workspace".into(),
    };
    let operation = make_operation(
        workspace.clone(),
        "initialize",
        Descendants::ActivateOnSuccess,
    );
    let permit = accepted(ledger.admit_mutation(1, operation.clone()).await)?;
    if !matches!(
        accepted(ledger.begin_mutation(&permit).await)?,
        MutationEntry::New
    ) {
        return Err(invalid());
    }
    if !matches!(
        accepted(ledger.begin_mutation(&permit).await)?,
        MutationEntry::Started
    ) {
        return Err(invalid());
    }
    accepted(ledger.publish_mutation(&permit, || Ok(())).await)?;
    accepted(ledger.finish_mutation(&permit, expected).await)?;
    ledger.close().await?;

    let ledger = Ledger::open(directory.to_owned(), config, false, 16_384).await?;
    let permit = accepted(ledger.admit_mutation(u64::MAX, operation.clone()).await)?;
    if permit.accepted_fence() != u64::MAX
        || !matches!(
            accepted(ledger.begin_mutation(&permit).await)?,
            MutationEntry::Settled(MutationOutcome::Completed { receipt })
                if receipt == serde_json::json!({"workspace_id":"probe-workspace"})
        )
    {
        return Err(invalid());
    }
    if ledger.admit_mutation(u64::MAX - 1, operation).await?.err()
        != Some(MutationRefusal::StaleFence {
            current_fence: u64::MAX,
        })
    {
        return Err(invalid());
    }

    let child: MutationPermit = accepted(ledger.admit_mutation(1, operation_for_slot()).await)?;
    accepted(ledger.begin_mutation(&child).await)?;
    verify_purge_evidence(&ledger).await?;
    let remove = operation_for_removal(workspace);
    let removal = accepted(ledger.admit_mutation(u64::MAX, remove).await)?;
    if ledger
        .publish_mutation(&child, || Ok(()))
        .await
        .err()
        .is_none_or(|error| error.code != "runtime_mutation_parent_superseded")
    {
        return Err(invalid());
    }
    accepted(ledger.begin_mutation(&removal).await)?;
    accepted(
        ledger
            .finish_mutation(
                &removal,
                MutationOutcome::Failed {
                    code: "probe_failure".into(),
                    detail: "synthetic failure".into(),
                },
            )
            .await,
    )?;
    if !matches!(accepted(ledger.begin_mutation(&removal).await)?,
        MutationEntry::Settled(MutationOutcome::Failed { code, .. }) if code == "probe_failure"
    ) {
        return Err(invalid());
    }

    // The sandbox scope can advance independently of a workspace at MAX.
    let sandbox = make_operation(MutationScope::Sandbox, "maintenance", Descendants::Preserve);
    accepted(ledger.admit_mutation(1, sandbox).await)?;
    ledger.reclaim_receipt_pages().await?;
    ledger.close().await
}

fn accepted<T>(result: Fenced<T>) -> Result<T> {
    result?.map_err(|_| invalid())
}

fn make_operation(
    scope: MutationScope,
    action: &'static str,
    descendants: Descendants,
) -> Mutation {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(action);
    Mutation {
        scope,
        action,
        rt_op_id: format!("{digest:x}"),
        originating_fence: 1,
        fingerprint: digest.into(),
        descendants,
        lifetime: if matches!(action, "initialize" | "remove") {
            MutationLifetime::Home
        } else {
            MutationLifetime::Runtime {
                boot_id: "a".repeat(32),
            }
        },
        historical_workspace: None,
        historical_worktree: None,
    }
}

fn operation_for_slot() -> Mutation {
    make_operation(
        MutationScope::AgentSlot {
            workspace: "probe-workspace".into(),
            slot: "probe-slot".into(),
        },
        "open",
        Descendants::Preserve,
    )
}

fn operation_for_removal(scope: MutationScope) -> Mutation {
    make_operation(scope, "remove", Descendants::Invalidate)
}

async fn verify_purge_evidence(ledger: &Ledger) -> Result<()> {
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;
    use sha2::{Digest, Sha256};

    let request = make_operation(
        MutationScope::AgentSlot {
            workspace: "probe-workspace".into(),
            slot: "probe-purge".into(),
        },
        "purge_agent_slot",
        Descendants::Preserve,
    );
    let receipt = PurgeAgentSlotReceipt {
        rt_op_id: request.rt_op_id.clone(),
        slot: AgentSlot::new("probe-purge"),
    };
    let permit = accepted(ledger.admit_mutation(1, request.clone()).await)?;
    accepted(ledger.begin_mutation(&permit).await)?;
    accepted(
        ledger
            .finish_mutation(
                &permit,
                MutationOutcome::Completed {
                    receipt: serde_json::to_value(&receipt).map_err(|_| invalid())?,
                },
            )
            .await,
    )?;
    let store = ledger.store_id().await?;
    let evidence = ledger
        .read_bounded_retirement_evidence(store.clone(), request.clone())
        .await?;
    let bytes = evidence.encode()?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let readback = retirement_inventory::BoundedRetirementEvidence::decode_verified(
        &bytes, &digest, &store, &request,
    )?;
    if readback.receipt() != &receipt || readback.active_revision() != evidence.active_revision() {
        return Err(invalid());
    }
    Ok(())
}
