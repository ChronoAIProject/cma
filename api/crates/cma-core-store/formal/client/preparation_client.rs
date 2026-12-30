use cma_core_store::sandbox_control_storage::preparation::rules::{
    held_preparation, PreparationAuthority,
};
use vstd::prelude::*;

verus! {
    pub fn linked_held_preparation(command_id: &str, attempt: Option<&str>) {
        let held = held_preparation(command_id, attempt);
        let reserved = held_preparation("command-a", Some("$worker"));
        let unreserved = held_preparation("command-b", None);
        assert(held.command_id@ == command_id@ && held.queued && held.revision == 1);
        let ghost exact = (&held.authority matches PreparationAuthority::LiveAttempt(holder) ==> attempt == Some(*holder)) &&
            (&reserved.authority matches PreparationAuthority::LiveAttempt(holder) && holder@ == "$worker"@) &&
            (unreserved.authority is Unreserved);
        assert(exact); // checks held_preparation_rule with preparation_client::linked_held_preparation in control_preparation::preserves_the_literal_holder_and_held_revision
    }
}
