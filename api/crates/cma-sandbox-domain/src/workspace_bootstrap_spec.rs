use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn create_prefix() -> Seq<u8> {
    seq![b'c', b'r', b'e', b'a', b't', b'e', b':']
}

pub open spec fn create_lease_id_rule(operation: &[u8], sandbox: &[u8], result: bool) -> bool {
    result == (operation@ == create_prefix() + sandbox@)
}

pub open spec fn lifecycle_bootstrap_rule(
    status: SandboxStatus, sandbox: &[u8], requested: &str, retained: Option<LifecycleBootstrap<'_>>, result: bool,
) -> bool {
    lifecycle_bootstrap_decision(status, sandbox@, requested, retained, result)
}

pub open spec fn lifecycle_bootstrap_decision(
    status: SandboxStatus, sandbox: Seq<u8>, requested: &str, retained: Option<LifecycleBootstrap<'_>>, result: bool,
) -> bool {
    result == match retained {
        None => false,
        Some(retained) => {
            let eligible = status == SandboxStatus::Provisioning && !retained.has_suspension
                && !retained.retired && !retained.failed && retained.origin_operation@ == requested@;
            let executing_create = match retained.lease {
                None => false,
                Some((kind, phase, operation)) =>
                    (kind == MajorOpKind::ProvisionSandbox || kind == MajorOpKind::ClaimPreparedSandbox)
                        && phase == OpExecPhase::Executing
                        && operation@ == create_prefix() + sandbox,
            };
            eligible && executing_create
        }
    }
}

pub open spec fn workspace_profile_slot_rule(
    profiles: &[WorkspaceProfileRef], index: Option<u16>, id: &str, revision: u32, result: bool,
) -> bool {
    result == match index {
        None => true,
        Some(index) => index < profiles@.len()
            && (profiles@[index as int].id.0@, profiles@[index as int].revision) == (id@, revision),
    }
}

pub open spec fn workspace_bootstrap_rule(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>, runtime: BootstrapRuntime<'_>,
    usage: BootstrapUse, result: bool,
) -> bool {
    let retained_child = (child.sandbox_id@, child.owner@) == (parent.sandbox_id@, parent.owner@)
        && child.profile_slot.is_some()
        && workspace_profile_slot_rule(
            parent.profiles, child.profile_slot, child.profile_id, child.profile_revision, true,
        );
    let usable_receiver = parent.credential_delivered && runtime.home == Some((true, false))
        && runtime.high_water > 0
        && match runtime.binding {
            Some((generation, Some(boot))) => generation == Some(runtime.high_water) && boot@.len() > 0,
            _ => false,
        };
    let inspect_ready = usage == BootstrapUse::Inspect && child.status == WorkspaceStatus::Ready
        && !(child.has_work_lease || child.failed || child.removed);
    let provisioning = parent.status == SandboxStatus::Provisioning && match parent.lifecycle {
        None => true,
        Some(retained) => lifecycle_bootstrap_decision(
            parent.status, parent.sandbox_id.spec_bytes(), retained.origin_operation, Some(retained), true,
        ),
    };
    result == (retained_child && usable_receiver && provisioning
        && (child.status == WorkspaceStatus::Preparing || inspect_ready))
}


pub open spec fn workspace_bootstrap_lineage_rule(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>, result: bool,
) -> bool {
    result == ((child.owner@, child.sandbox_id@) == (parent.owner@, parent.sandbox_id@)
        && (child.status is Preparing || child.status is Ready)
        && !child.failed && !child.removed
        && match child.profile_slot {
            Some(slot) => slot < parent.profiles@.len()
                && parent.profiles@[slot as int].id.0@ == child.profile_id@
                && parent.profiles@[slot as int].revision == child.profile_revision,
            None => false,
        })
}

pub open spec fn workspace_preparation_deferred_rule(
    parent: BootstrapParent<'_>, child: BootstrapWorkspace<'_>, recovery_present: bool,
    runtime_present: bool, result: bool,
) -> bool {
    let admitted_parent = match parent.lifecycle {
        Some(retained) => lifecycle_bootstrap_decision(
            parent.status, parent.sandbox_id.spec_bytes(), retained.origin_operation, Some(retained), true,
        ),
        None => false,
    };
    result == (admitted_parent && workspace_bootstrap_lineage_rule(parent, child, true)
        && child.status is Preparing && !recovery_present
        && !(parent.credential_delivered && runtime_present))
}

}
