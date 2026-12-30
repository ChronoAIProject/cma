use cma_usage::budget::legacy_write;
use vstd::prelude::*;

verus! {

pub fn check_legacy_write() {
    let available = legacy_write("turn:agent:2", false);
    assert(available.is_some()); // checks legacy_write_rule as legacy_budget_write with check_legacy_write in budget::legacy_write::tests::legacy_budget_write_preserves_the_certification_fence
    let write = available.unwrap();
    assert(write.key@ == "turn:agent:2"@);
    assert(write.schema_version == 1);
    assert(write.guarded_field@ == "record.certification"@);
    assert(!write.must_exist && write.upsert);
    let retained = legacy_write("turn:agent:2", true);
    assert(retained.is_none());
}

}
