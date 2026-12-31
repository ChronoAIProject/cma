use cma_core_store::sandbox_control_storage::preparation::rules::{
    held_preparation, preparation_available, preparation_lease, PreparationAuthority,
};
use vstd::prelude::*;

verus! {
    pub fn linked_preparation_available() {
        let plan = preparation_available();
        let ghost exact = plan.queued.0@ == "queued"@ && plan.queued.1
            && plan.either@ == "$or"@
            && plan.missing.0@ == "preparation"@ && plan.missing.1@ == "$exists"@ && !plan.missing.2
            && plan.expiry.0@ == "$expr"@ && plan.expiry.1@ == "$lte"@
            && plan.expiry.2@ == "$preparation.until"@ && plan.expiry.3@ == "$$NOW"@;
        assert(exact); // checks preparation_available_rule with preparation_client::linked_preparation_available in control_preparation::availability_includes_the_exact_server_expiry
    }

    pub fn linked_preparation_lease(attempt: &str) {
        let plan = preparation_lease(attempt);
        let literal = preparation_lease("$worker");
        let ghost exact = plan.set@ == "$set"@ && plan.preparation@ == "preparation"@
            && plan.attempt.0@ == "attempt"@ && plan.attempt.1@ == "$literal"@ && plan.attempt.2@ == attempt@
            && plan.expiry.0@ == "until"@ && plan.expiry.1@ == "$add"@ && plan.expiry.2@ == "$$NOW"@
            && plan.expiry.3 == 15_000 && literal.attempt.2@ == "$worker"@;
        assert(exact); // checks preparation_lease_rule with preparation_client::linked_preparation_lease in control_preparation::lease_writes_the_literal_attempt_and_original_duration
    }

    pub fn linked_held_preparation(command_id: &str, attempt: Option<&str>) {
        let held = held_preparation(command_id, attempt);
        let reserved = held_preparation("command-a", Some("$worker"));
        let unreserved = held_preparation("command-b", None);
        let ghost exact = held.command_id@ == command_id@ && held.queued && held.revision == 1
            && held.id_field@ == "_id"@ && held.revision_field@ == "revision"@ && held.queued_field@ == "queued"@
            && held.attempt_field@ == "preparation.attempt"@
            && held.missing.0@ == "preparation"@ && held.missing.1@ == "$exists"@ && !held.missing.2
            && held.expiry.0@ == "$expr"@ && held.expiry.1@ == "$gt"@
            && held.expiry.2@ == "$preparation.until"@ && held.expiry.3@ == "$$NOW"@
            && (&held.authority matches PreparationAuthority::LiveAttempt(holder) ==> attempt == Some(*holder)) &&
            (&reserved.authority matches PreparationAuthority::LiveAttempt(holder) && holder@ == "$worker"@) &&
            (unreserved.authority is Unreserved);
        assert(exact); // checks held_preparation_rule with preparation_client::linked_held_preparation in control_preparation::preserves_the_literal_holder_and_held_revision
    }
}
