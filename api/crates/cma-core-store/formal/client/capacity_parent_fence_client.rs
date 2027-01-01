use cma_core_store::agent_capacity_recovery::parent_fence::recovery_parent_fence_plan;
use vstd::prelude::*;

verus! {
    fn fence_preserves_exact_revision_and_write() {
        let observed = recovery_parent_fence_plan("parent", 1, 29, "owner");
        assert(observed.id.0@ == "_id"@ && observed.id.1@ == "parent"@);
        assert(observed.owner.0@ == "owner"@ && observed.owner.1@ == "owner"@);
        assert(observed.schema.0@ == "document_schema_version"@ && observed.schema.1 == 1);
        assert(observed.revision.0@ == "revision"@ && observed.revision.1 == 29);
        assert(observed.increment.0@ == "$inc"@ && observed.increment.1@ == "capacity_recovery_fence"@ && observed.increment.2 == 1);
        assert(observed.nested_revision.0@ == "record.revision"@ && observed.nested_revision.1 == 29); // checks recovery_parent_fence_rule with capacity_parent_fence_client::fence_preserves_exact_revision_and_write in recovery_parent_fence::exact_parent_filter_and_write_preserve_bson_types
    }
}
