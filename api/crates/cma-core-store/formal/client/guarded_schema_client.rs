use cma_core_store::guarded::rules::{lifecycle_schema, runtime_generation};
use cma_core_store::guarded::RuntimeGenerationField;
use vstd::prelude::*;

verus! {
    pub fn guarded_writes_use_the_stored_names() {
        let schema = lifecycle_schema();
        let ghost every = schema.generation@ == "runtime_generation"@
            && schema.nested_generations@[0]@ == "record.conversation.runtime_generation"@
            && schema.nested_generations@[1]@ == "record.runtime.provision_generation"@
            && schema.terminal@[0]@ == "retired"@
            && schema.terminal@[1]@ == "deleted"@
            && schema.terminal@[2]@ == "removed"@;
        assert(every); // checks lifecycle_schema_rule with guarded_schema_client::guarded_writes_use_the_stored_names in guarded::guarded_filters_use_the_stored_fields
    }

    pub fn each_lifecycle_selects_its_own_generation() {
        let agent = runtime_generation(RuntimeGenerationField::AgentConversation);
        let sandbox = runtime_generation(RuntimeGenerationField::SandboxProvision);
        assert(agent is First && sandbox is Second); // checks runtime_generation_rule with guarded_schema_client::each_lifecycle_selects_its_own_generation in guarded::a_metadata_write_compares_the_generation_of_its_owner
    }
}
