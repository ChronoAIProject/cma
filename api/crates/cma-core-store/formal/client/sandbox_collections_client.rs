use cma_core_store::sandbox_storage::collections::{
    sandbox_startup_collections, StartupCollectionNames,
};
use vstd::prelude::*;

verus! {
    pub fn original_storage_order(names: StartupCollectionNames) {
        let collections = sandbox_startup_collections(&names);
        let ghost exact = collections@[0]@ == names.settings@
            && collections@[1]@ == names.budget@
            && collections@[2]@ == "sandbox_sessions"@
            && collections@[3]@ == "sandbox_retained_availability"@
            && collections@[4]@ == "sandboxes"@
            && collections@[5]@ == names.schema_floor@
            && collections@[6]@ == names.credential_issuance@
            && collections@[7]@ == names.workspaces@
            && collections@[8]@ == names.worktrees@
            && collections@[9]@ == "agents"@
            && collections@[10]@ == names.access_tools@
            && collections@[11]@ == names.access_requests@
            && collections@[12]@ == names.reuse_bindings@
            && collections@[13]@ == names.first_messages@
            && collections@[14]@ == names.agent_log@
            && collections@[15]@ == "agent_suggestions"@
            && collections@[16]@ == "agent_channel_usage"@
            && collections@[17]@ == "channel_usage_events"@
            && collections@[18]@ == "agent_commands"@
            && collections@[19]@ == names.agent_artifacts@
            && collections@[20]@ == names.media_uploads@
            && collections@[21]@ == names.sandbox_controls@
            && collections@[22]@ == "agent_command_orders"@
            && collections@[23]@ == names.resource_policies@
            && collections@[24]@ == names.resource_shares@
            && collections@[25]@ == names.share_commands@
            && collections@[26]@ == "sandbox_events"@
            && collections@[27]@ == names.usage_states@
            && collections@[28]@ == names.usage_events@
            && collections@[29]@ == names.sandbox_billing@
            && collections@[30]@ == names.sandbox_admissions@
            && collections@[31]@ == names.checkpoints@
            && collections@[32]@ == names.warm_sandboxes@
            && collections@[33]@ == names.native_prepared@;
        assert(exact); // checks sandbox_startup_collections_rule with sandbox_collections_client::original_storage_order in sandbox_collections::keeps_original_collection_order_and_owner_names
    }
}
