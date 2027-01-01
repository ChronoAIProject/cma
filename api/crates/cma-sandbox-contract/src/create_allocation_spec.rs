verus! {

pub open spec fn create_dispatch_identity_rule(
    admitted_sandbox_id: &str,
    admitted_generation: u64,
    sandbox_id: &str,
    runtime_generation: u64,
) -> bool {
    admitted_sandbox_id@ == sandbox_id@ && admitted_generation == runtime_generation
}

}
