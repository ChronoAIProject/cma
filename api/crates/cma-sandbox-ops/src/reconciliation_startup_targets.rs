//! Conservative overlap detection; uncertainty retains the original serial path.
pub mod rules;

use layer2_core::sandbox::Sandbox;
use layer3_adapter::{
    agent_sandbox::{native_member_identity, NativePoolClaim},
    RuntimeHandle, SandboxAdapter,
};

use crate::sandbox::reconciliation_checkpoint::startup_binding_limit;

use rules::{
    startup_target_home, startup_target_runtime, startup_targets_disjoint, AmbiguousStartupTarget,
    StartupClaim, StartupHome, StartupHomeReceipt, StartupNativeHome, StartupPool, StartupRuntime,
    StartupTargetAlias,
};

// formal: blocked — Read provider headroom only for the independent target selector's exact handles, then apply startup_binding_limit. | reconciliation_loss::startup_binding_requires_headroom_for_every_independent_handle
pub fn binding_concurrency<'a>(
    adapter: &dyn SandboxAdapter,
    sandboxes: impl Iterator<Item = &'a Sandbox>,
) -> usize {
    let Ok(handles) = independent(sandboxes) else {
        return startup_binding_limit(0, None);
    };
    startup_binding_limit(handles.len(), adapter.startup_binding_headroom(&handles))
}

// formal: blocked — Legacy Sandbox and native handle parsing supply unfiltered observations; startup_target_runtime, startup_target_home and startup_targets_disjoint choose aliases and serial fallback. | startup_targets::startup_overlap_uses_all_actual_binding_aliases
pub fn independent<'a>(
    sandboxes: impl Iterator<Item = &'a Sandbox>,
) -> Result<Vec<RuntimeHandle>, &'static str> {
    let claim: for<'claim> fn(&'claim NativePoolClaim) -> StartupClaim<'claim> =
        |claim| StartupClaim {
            name: &claim.name,
            uid: &claim.uid,
            member: claim.sandbox_name.as_deref(),
        };
    let mut seen = Vec::new();
    let mut handles = Vec::new();
    for sandbox in sandboxes {
        let current = sandbox
            .runtime
            .as_ref()
            .map(|runtime| RuntimeHandle::new(runtime.runtime_id.clone()));
        let suspended = sandbox
            .lifecycle
            .suspended_runtime
            .as_ref()
            .map(|runtime| RuntimeHandle::new(runtime.runtime_id.clone()));
        let observed_current = current.as_ref().map(runtime_observation);
        let observed_suspended = suspended.as_ref().map(runtime_observation);
        let current_aliases = startup_target_runtime(observed_current)
            .map_err(|AmbiguousStartupTarget| "ambiguous_targets")?;
        let suspended_aliases = startup_target_runtime(observed_suspended)
            .map_err(|AmbiguousStartupTarget| "ambiguous_targets")?;
        let home = sandbox.lifecycle.home.as_ref().map(|home| StartupHome {
            volume: &home.request.volume_id,
            receipt: home.receipt.as_ref().map(|receipt| StartupHomeReceipt {
                storage: &receipt.storage_reference,
                generation: &receipt.storage_generation,
                native: receipt
                    .native_authority
                    .as_ref()
                    .map(|origin| StartupNativeHome {
                        claim: claim(&origin.claim),
                        member_uid: &origin.sandbox_uid,
                        pvc_uid: &origin.pvc_uid,
                    }),
            }),
            pool: home.native_pool.as_ref().map(|pool| StartupPool {
                cleanup: pool.cleanup.is_some(),
                assigned: pool.claim.as_ref().map(claim),
            }),
        });
        let home_aliases = startup_target_home(observed_current, observed_suspended, home)
            .map_err(|AmbiguousStartupTarget| "ambiguous_targets")?;
        let owned: Vec<_> = current_aliases
            .into_iter()
            .chain(suspended_aliases)
            .chain(home_aliases)
            .flatten()
            .collect();
        let prior: Vec<_> = seen
            .iter()
            .map(|(kind, value): &(_, String)| StartupTargetAlias { kind: *kind, value })
            .collect();
        if !startup_targets_disjoint(&prior, &owned) {
            return Err("overlapping_targets");
        }
        seen.extend(
            owned
                .into_iter()
                .map(|alias| (alias.kind, alias.value.to_owned())),
        );
        handles.extend(current);
        handles.extend(suspended);
    }
    Ok(handles)
}

// formal: blocked — The provider parser validates and returns the exact native name and UID associated with the legacy runtime handle. startup_target_runtime consumes the parser outcome. | startup_targets::startup_overlap_uses_all_actual_binding_aliases
fn runtime_observation(handle: &RuntimeHandle) -> StartupRuntime<'_> {
    StartupRuntime {
        handle: handle.as_str(),
        member: native_member_identity(handle).map_err(|_| AmbiguousStartupTarget),
    }
}
