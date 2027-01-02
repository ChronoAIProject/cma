use cma_operation_runner::fenced_timeout::{create_workspace_memory_target::*, create_workspace_runtime::WorkspaceParentPolicy,create_workspace_memory_custody::MemoryWorkspaceCustodyError};
use cma_sandbox_domain::{profiles::WorkspaceProfileRef,status::{SandboxStatus,WorkspaceStatus}, workspace_bootstrap::{BootstrapParent,BootstrapRuntime,BootstrapWorkspace,BootstrapUse,workspace_bootstrap_rule}};
use vstd::prelude::*;

verus! {

pub fn check_memory_workspace_receiver(profiles: &[WorkspaceProfileRef])
    requires profiles@.len() > 0,
{
    let parent = BootstrapParent { sandbox_id:"sandbox",owner:"owner",status:SandboxStatus::Active,lifecycle:None,profiles:&[],credential_delivered:true };
    let child = BootstrapWorkspace { sandbox_id:"sandbox",owner:"owner",status:WorkspaceStatus::Preparing,profile_slot:None,profile_id:"profile",profile_revision:1,has_work_lease:true,failed:false,removed:false };
    let policy = WorkspaceParentPolicy {parent,child,runtime:BootstrapRuntime {high_water:7,binding:Some((Some(7),Some("boot"))),home:Some((true,false))},capturing:false,archive_pending:false};
    let accepted = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let no_runtime = memory_workspace_receiver(policy,None,Some(13u64));
    let zero = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(0),boot:Some("boot")}),Some(13u64));
    let wrong = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(8),boot:Some("boot")}),Some(13u64));
    let no_boot = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:None}),Some(13u64));
    let no_home = memory_workspace_receiver::<u64>(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),None);
    let capture = memory_workspace_receiver(WorkspaceParentPolicy {capturing:true,..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let foreign = memory_workspace_receiver(WorkspaceParentPolicy {child:BootstrapWorkspace {owner:"foreign",..child},..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let empty_boot = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("")}),Some(13u64));
    let high_zero = memory_workspace_receiver(WorkspaceParentPolicy {runtime:BootstrapRuntime {high_water:0,..policy.runtime},..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(0),boot:Some("boot")}),Some(13u64));
    let no_generation = memory_workspace_receiver(policy,Some(MemoryRuntimeBinding {runtime:"handle",generation:None,boot:Some("boot")}),Some(13u64));
    let paused = memory_workspace_receiver(WorkspaceParentPolicy {parent:BootstrapParent {status:SandboxStatus::Paused,..parent},..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let archive = memory_workspace_receiver(WorkspaceParentPolicy {archive_pending:true,..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let no_credentials = memory_workspace_receiver(WorkspaceParentPolicy {parent:BootstrapParent {credential_delivered:false,..parent},..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let foreign_sandbox = memory_workspace_receiver(WorkspaceParentPolicy {child:BootstrapWorkspace {sandbox_id:"foreign",..child},..policy},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let profile = &profiles[0];
    let bootstrap = WorkspaceParentPolicy {parent:BootstrapParent {status:SandboxStatus::Provisioning,profiles,..parent},child:BootstrapWorkspace {profile_slot:Some(0),profile_id:profile.id.as_str(),profile_revision:profile.revision,..child},..policy};
    let provisioning = memory_workspace_receiver(bootstrap,Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    let wrong_slot = memory_workspace_receiver(WorkspaceParentPolicy {child:BootstrapWorkspace {profile_slot:None,..bootstrap.child},..bootstrap},Some(MemoryRuntimeBinding {runtime:"handle",generation:Some(7),boot:Some("boot")}),Some(13u64));
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); reveal_strlit("boot"); reveal_strlit("sandbox"); reveal_strlit(""); assert(workspace_bootstrap_rule(bootstrap.parent,bootstrap.child,bootstrap.runtime,BootstrapUse::Prepare,true)); }
    assert(accepted matches Some(receiver) && receiver.runtime@ == "handle"@ && receiver.generation == 7 && receiver.boot@ == "boot"@ && receiver.home == 13); // checks memory_workspace_receiver_result with create_workspace_memory_target_client::check_memory_workspace_receiver in create_workspace_memory_target::memory_receiver_requires_exact_parent_current_generation_and_home
    assert(no_runtime is None);
    assert(zero is None);
    assert(wrong is None);
    assert(no_boot is None);
    assert(no_home is None);
    assert(capture is None);
    assert(foreign is None);
    assert(archive is None);
    assert(no_credentials is None);
    assert(foreign_sandbox is None);
    assert(provisioning is Some);
    assert(wrong_slot is None);
    assert(empty_boot is None);
    assert(high_zero is None);
    assert(no_generation is None);
    assert(paused is None);
}

pub fn check_memory_workspace_receiver_identity() {
    let good = memory_workspace_receiver_identity::<u64,u64>(MemoryReceiver {runtime:"handle",generation:7,boot:"boot",home:Some(Ok(13))});
    let missing = memory_workspace_receiver_identity::<u64,u64>(MemoryReceiver {runtime:"handle",generation:7,boot:"boot",home:None});
    let corrupt = memory_workspace_receiver_identity::<u64,u64>(MemoryReceiver {runtime:"handle",generation:7,boot:"boot",home:Some(Err(19))});
    assert((good matches Ok(target) && target.runtime@ == "handle"@ && target.generation == 7 && target.boot@ == "boot"@ && target.home == 13) && missing == Err(MemoryWorkspaceCustodyError::Conflict) && corrupt == Err(MemoryWorkspaceCustodyError::Observation(19))); // checks memory_workspace_receiver_identity_result with create_workspace_memory_target_client::check_memory_workspace_receiver_identity in create_workspace_memory_target::memory_receiver_preserves_attachment_error_and_identity
}

}
