use cma_operation_runner::fenced_timeout::create_workspace_process::*;
use vstd::prelude::*;

verus! {

pub fn check_workspace_process_open() {
    let invalid_model = workspace_process_open::<u64,u64>(Err(19),true,false,1,None);
    let inconsistent = workspace_process_open::<u64,u64>(Ok(()),true,false,1,Some(7));
    let missing = workspace_process_open::<u64,u64>(Ok(()),true,true,0,None);
    let accepted = workspace_process_open::<u64,u64>(Ok(()),true,false,0,Some(7));
    let delivered_ready = workspace_process_open::<u64,u64>(Ok(()),true,true,1,Some(7));
    let undelivered = workspace_process_open::<u64,u64>(Ok(()),false,false,1,Some(7));
    assert(invalid_model == Err(WorkspaceProcessError::Model(19)) && inconsistent == Err(WorkspaceProcessError::Invalid) && missing == Err(WorkspaceProcessError::Invalid) && accepted == Ok(7) && undelivered == Ok(7) && delivered_ready == Ok(7)); // checks workspace_process_open_result with create_workspace_process_client::check_workspace_process_open in create_workspace_process::process_open_preserves_model_error_and_credential_order
}

pub fn check_workspace_process_home() {
    let accepted = workspace_process_home("sandbox",Some(7),Some(19u64));
    let missing = workspace_process_home::<u64>("sandbox",Some(7),None);
    let no_generation = workspace_process_home("sandbox",None,Some(19u64));
    assert((accepted matches Some(plan) && plan.sandbox@ == "sandbox"@ && plan.generation == 7 && plan.home == 19) && missing is None && no_generation is None); // checks workspace_process_home_result with create_workspace_process_client::check_workspace_process_home in create_workspace_process::process_home_preserves_actual_attachment_and_generation
}

pub fn check_workspace_process_request() {
    let accepted = workspace_process_request::<u64,u64>(WorkspaceProcessHome {sandbox:"sandbox",generation:7,home:Ok(19)});
    let rejected = workspace_process_request::<u64,u64>(WorkspaceProcessHome {sandbox:"sandbox",generation:7,home:Err(31)});
    assert((accepted matches Some(plan) && plan.sandbox@ == "sandbox"@ && plan.generation == 7 && plan.home == 19) && rejected is None); // checks workspace_process_request_result with create_workspace_process_client::check_workspace_process_request in create_workspace_process::process_request_preserves_selected_home_identity
}

pub fn check_workspace_process_match() {
    let bad = workspace_process_match::<u64>(Err(31),None,"observed");
    let legacy = workspace_process_match::<u64>(Ok(()),None,"observed");
    let same = workspace_process_match::<u64>(Ok(()),Some("observed"),"observed");
    let replacement = workspace_process_match::<u64>(Ok(()),Some("original"),"observed");
    proof {reveal_strlit("original");reveal_strlit("observed");}
    assert(bad is None && legacy == Some(true) && same == Some(true) && replacement == Some(false)); // checks workspace_process_match_result with create_workspace_process_client::check_workspace_process_match in create_workspace_process::process_observation_validates_before_boot_match
}

}
