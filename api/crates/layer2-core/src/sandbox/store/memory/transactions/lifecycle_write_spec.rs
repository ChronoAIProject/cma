vstd::prelude::verus! {

pub open spec fn lifecycle_agent_revision_rule(
    stored: Option<u64>,
    expected: u64,
    proposed: u64,
    result: Result<(), LifecycleWriteRefusal>,
) -> bool {
    let exact = stored == Some(expected) && proposed as int == expected as int + 1;
    match result {
        Ok(()) => exact,
        Err(LifecycleWriteRefusal::Missing) => stored is None,
        Err(LifecycleWriteRefusal::Conflict) => stored is Some && !exact,
    }
}

} // verus!
