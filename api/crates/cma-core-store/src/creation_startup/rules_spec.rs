verus! {

pub open spec fn creation_startup_schema_rule(plan: CreationSchemaPlan) -> bool {
    &&& plan.collection@ == "sandbox_creation_proofs"@
    &&& plan.owner_index@ == "creation_proof_owner"@
    &&& plan.owner_keys@[0].0@ == "owner"@
    &&& plan.owner_keys@[1].0@ == "_id"@
    &&& plan.pending_index@ == "creation_proof_pending_lease"@
    &&& plan.pending_keys@[0].0@ == "epoch"@
    &&& plan.pending_keys@[1].0@ == "state.kind"@
    &&& plan.pending_keys@[2].0@ == "lease_until"@
    &&& forall |i: int| 0 <= i < 2 ==> #[trigger] plan.owner_keys@[i].1 == 1
    &&& forall |i: int| 0 <= i < 3 ==> #[trigger] plan.pending_keys@[i].1 == 1
}

pub open spec fn creation_coverage_prepared_rule(health: CoverageHealth, prepared: bool) -> bool {
    prepared <==> (health is Healthy || health is Held)
}

pub open spec fn creation_coverage_startup_rule(
    health: CoverageHealth, started: Result<CoverageStartup, MissingCreationCoverage>,
) -> bool {
    &&& (started is Err) <==> (health is Missing)
    &&& started matches Ok(flags) ==> {
        &&& flags.held == (health is Held || health is Invalid)
        &&& flags.pending_hold == (health is Invalid)
    }
}

}
