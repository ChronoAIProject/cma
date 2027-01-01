verus! {

pub open spec fn revive_rolls_back_rule(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase, rolls_back: bool) -> bool {
    rolls_back <==> phase is FencingRollback && kind is ReviveSandbox && resource is Sandbox
}

pub open spec fn spent_generation_rule<T>(issued: Option<&T>, generation: u64, taken: Option<u64>) -> bool {
    &&& taken is Some <==> issued is Some
    &&& taken is Some ==> taken->0 == generation
}

} // verus!
