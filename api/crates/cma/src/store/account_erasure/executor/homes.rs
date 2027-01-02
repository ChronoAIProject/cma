//! Runtime and Home finality: Pods, Sandbox resources, Claims and PVCs.
//!
//! The scope is every Sandbox the receipt ever knew. Runtimes of every
//! generation must be absent from the complete runtime census, and every Home
//! of a scoped Sandbox absent from the complete Home inventory, whether or not
//! its attachment is known. A retained native Home also needs its provider's
//! exact allocation check: the original Claim and Sandbox, their Pods and PVC.
//! Attachments are retained in the checkpoint so the proof survives the
//! erasure of the Sandbox rows that recorded them.
use super::super::home_inventory_rules::{
    allocation_probe, inventory_clear, listed_home_matches, native_census_required,
    native_inventory_enabled, AllocationProbe, ListedHome,
};
use super::super::retirement_executor_rules::physical_home_clear;
use super::providers::{keys_absent, retained_issuances, Retained};
use super::*;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::HomeVolumeAttachment;
use std::collections::BTreeSet;

/// The original and every superseded Home volume of a Sandbox.
pub(super) fn home_volumes(sandbox: &Sandbox) -> impl Iterator<Item = &str> {
    sandbox
        .lifecycle
        .home
        .iter()
        .map(|home| home.request.volume_id.as_str())
        .chain(
            sandbox
                .lifecycle
                .superseded_homes
                .iter()
                .map(|superseded| superseded.home.request.volume_id.as_str()),
        )
}

/// Every provisioned Home of a Sandbox as the provider attached it.
pub(super) fn attachments(sandbox: &Sandbox) -> Vec<HomeVolumeAttachment> {
    sandbox
        .lifecycle
        .home
        .iter()
        .map(|home| home.as_ref())
        .chain(
            sandbox
                .lifecycle
                .superseded_homes
                .iter()
                .map(|superseded| superseded.home.as_ref()),
        )
        .filter_map(|home| {
            home.receipt.as_ref().map(|receipt| HomeVolumeAttachment {
                request: home.request.clone(),
                receipt: receipt.clone(),
            })
        })
        .collect()
}

/// Retain attachments not yet in the checkpoint.
pub(super) fn retain(into: &mut Vec<HomeVolumeAttachment>, found: Vec<HomeVolumeAttachment>) {
    for attachment in found {
        if !into
            .iter()
            .any(|kept| kept.request.volume_id == attachment.request.volume_id)
        {
            into.push(attachment);
        }
    }
}

/// What the providers report for a set of Sandboxes and Homes.
#[derive(Debug, Default)]
pub(super) struct Physical {
    /// Live runtimes and Home volumes the providers listed.
    pub present: Vec<String>,
    /// Homes whose exact absence the provider could not prove.
    pub unproven: Vec<String>,
}

/// Whether Warm Pool v2 zero-LIST mode replaces legacy fleet inventories with
/// the native Claim/Sandbox/Pod/PVC census plus exact native allocation checks.
// formal: core — Select zero-LIST mode only from the configured native inventory. | Native pool adapter | Pass the actual pool setting or its absence to the checked mode rule. | store::account_erasure::home_inventory_rules::native_inventory_enabled
pub(super) fn zero_list_native(executor: &ErasureExecutor) -> bool {
    native_inventory_enabled(
        executor
            .adapter
            .native_pools()
            .map(|pools| pools.zero_list_enabled()),
    )
}

/// Observe every runtime and Home of the scope: the complete runtime census
/// and each Sandbox's exact runtime read first, then the complete Home
/// inventory matched by Sandbox as well as by known volume, then each retained
/// native Home's exact allocation absence. No Home is read while a runtime
/// lives, and an adapter without a Home authority proves nothing.
// formal: core — Use the configured inventory mode to observe physical resources. | Runtime and Home providers | Forward the full Sandbox and Home scope and the checked native inventory mode to the observer. | store::account_erasure::home_inventory_rules::native_inventory_enabled
pub(super) async fn observe(
    executor: &ErasureExecutor,
    sandboxes: &BTreeSet<String>,
    homes: &[HomeVolumeAttachment],
    volume_ids: &BTreeSet<String>,
) -> Result<Physical, ErasureFailure> {
    observe_physical(
        executor.adapter.as_ref(),
        zero_list_native(executor),
        sandboxes,
        homes,
        volume_ids,
    )
    .await
}

// formal: core — Preserve the runtime, Home inventory and exact probe order. | Runtime and Home providers | Gate each read on the checked observation of the preceding stage and preserve every matched or unproven volume. | store::account_erasure::home_inventory_rules::inventory_clear
async fn observe_physical(
    adapter: &dyn SandboxAdapter,
    native_inventory: bool,
    sandboxes: &BTreeSet<String>,
    homes: &[HomeVolumeAttachment],
    volume_ids: &BTreeSet<String>,
) -> Result<Physical, ErasureFailure> {
    let mut physical = Physical::default();
    if native_inventory {
        physical.present = read_native_census(adapter, sandboxes).await?;
    } else {
        let census = adapter
            .runtime_inventory()
            .await
            .map_err(|_| unavailable())?;
        for runtime in census {
            if sandboxes.contains(&runtime.sandbox_id) {
                physical.present.push(format!(
                    "runtime:{}:{}",
                    runtime.sandbox_id, runtime.generation
                ));
            }
        }
        for id in sandboxes {
            if adapter
                .runtime_exists_for_sandbox(id)
                .await
                .map_err(|_| unavailable())?
            {
                physical.present.push(format!("runtime:{id}"));
            }
        }
    }
    if !inventory_clear(physical.present.len()) {
        return Ok(physical);
    }
    let volumes = adapter.home_volumes().ok_or_else(unavailable)?;
    if !native_inventory {
        let live = volumes.inventory().await.map_err(|_| unavailable())?;
        let membership: Vec<_> = live
            .iter()
            .map(|attachment| ListedHome {
                volume: attachment.request.volume_id.as_str(),
                scoped_sandbox: sandboxes.contains(&attachment.request.sandbox_id),
                known_volume: volume_ids.contains(attachment.request.volume_id.as_str()),
            })
            .collect();
        physical.present.extend(
            listed_home_matches(&membership)
                .into_iter()
                .map(str::to_owned),
        );
        if !inventory_clear(physical.present.len()) {
            return Ok(physical);
        }
    }
    for home in homes {
        match allocation_probe(native_inventory, home.request.policy.is_native_vct()) {
            AllocationProbe::ConfirmExact => {
                if volumes.confirm_allocation_absent(home).await.is_err() {
                    physical.unproven.push(home.request.volume_id.clone());
                }
            }
            AllocationProbe::Unproven => physical.unproven.push(home.request.volume_id.clone()),
            AllocationProbe::Skip => {}
        }
    }
    Ok(physical)
}

/// Every native Claim, Sandbox, Pod and PVC of any generation still attributed
/// to the scope, whether or not a Home attachment records it. An adapter
/// without a native census proves nothing.
// formal: core — Read native resources for the original Sandbox scope. | Native runtime adapter | Forward the exact scope to the observer and preserve its result. | store::account_erasure::home_inventory_rules::native_census_required
pub(super) async fn native_census(
    executor: &ErasureExecutor,
    sandboxes: &BTreeSet<String>,
) -> Result<Vec<String>, ErasureFailure> {
    read_native_census(executor.adapter.as_ref(), sandboxes).await
}

// formal: core — Only the empty Sandbox scope bypasses the native census. | Native runtime adapter | Send the original scope when the checked census rule requires it and keep a provider failure unavailable. | store::account_erasure::home_inventory_rules::native_census_required
async fn read_native_census(
    adapter: &dyn SandboxAdapter,
    sandboxes: &BTreeSet<String>,
) -> Result<Vec<String>, ErasureFailure> {
    if !native_census_required(sandboxes.len()) {
        return Ok(Vec::new());
    }
    adapter
        .native_sandbox_census(sandboxes)
        .await
        .map_err(|_| unavailable())
}

/// Pre-purge gate: the Sandbox's runtime and exact Homes are absent and the
/// provider proves none of its managed keys or Mint operations active, under
/// the Sandbox's own custody grant.
// formal: core — Check physical absence before asking the provider about issued keys and Mint operations. | Sandbox, Home and key providers | Send both complete observation counts to the checked absence rule and forward the key verdict only after physical clearance. | store::account_erasure::retirement_executor_rules::physical_home_clear
pub(super) async fn sandbox_released(
    executor: &ErasureExecutor,
    owner: &SubjectId,
    sandbox: &Sandbox,
    known: &Retained,
) -> Result<bool, ErasureFailure> {
    let scope = BTreeSet::from([sandbox.id.as_str().to_owned()]);
    let volume_ids = home_volumes(sandbox).map(str::to_owned).collect();
    let physical = observe(executor, &scope, &attachments(sandbox), &volume_ids).await?;
    if !physical_home_clear(physical.present.len(), physical.unproven.len()) {
        return Ok(false);
    }
    let mut retained = retained_issuances(&executor.db, sandbox).await?;
    retained.keys.extend(known.keys.iter().cloned());
    retained.operations.extend(known.operations.iter().cloned());
    keys_absent(executor, owner, Some(sandbox), &retained).await
}

#[cfg(test)]
#[path = "homes_tests.rs"]
mod tests;
