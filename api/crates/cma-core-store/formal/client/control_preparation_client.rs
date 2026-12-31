use cma_core_store::sandbox_control_storage::preparation::rules::{
    held_preparation, preparation_available, preparation_claim, preparation_lease,
    preparation_release, preparation_renewal, PreparationAuthority,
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
        assert(exact); // checks preparation_available_rule with control_preparation_client::linked_preparation_available in control_preparation::availability_includes_the_exact_server_expiry
    }

    pub fn linked_preparation_lease(attempt: &str) {
        let plan = preparation_lease(attempt);
        let literal = preparation_lease("$worker");
        let ghost exact = plan.set@ == "$set"@ && plan.preparation@ == "preparation"@
            && plan.attempt.0@ == "attempt"@ && plan.attempt.1@ == "$literal"@ && plan.attempt.2@ == attempt@
            && plan.expiry.0@ == "until"@ && plan.expiry.1@ == "$add"@ && plan.expiry.2@ == "$$NOW"@
            && plan.expiry.3 == 15_000 && literal.attempt.2@ == "$worker"@;
        assert(exact); // checks preparation_lease_rule with control_preparation_client::linked_preparation_lease in control_preparation::lease_writes_the_literal_attempt_and_original_duration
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
        assert(exact); // checks held_preparation_rule with control_preparation_client::linked_held_preparation in control_preparation::preserves_the_literal_holder_and_held_revision
    }

    pub fn linked_preparation_claim(command: &str) {
        let plan = preparation_claim(command);
        let named = preparation_claim("command-b");
        let ghost exact = plan.command.0@ == "_id"@ && plan.command.1@ == command@
            && plan.revision.0@ == "revision"@ && plan.revision.1 == 1
            && plan.available.queued.0@ == "queued"@ && plan.available.queued.1
            && plan.available.either@ == "$or"@
            && plan.available.missing.0@ == "preparation"@ && plan.available.missing.1@ == "$exists"@
            && !plan.available.missing.2 && plan.available.expiry.0@ == "$expr"@
            && plan.available.expiry.1@ == "$lte"@ && plan.available.expiry.2@ == "$preparation.until"@
            && plan.available.expiry.3@ == "$$NOW"@ && named.command.1@ == "command-b"@;
        assert(exact); // checks control_preparation_claim_rule with control_preparation_client::linked_preparation_claim in control_preparation::claim_keeps_the_available_predicate_and_exact_command
    }

    pub fn linked_preparation_renewal(matched: u64) {
        let confirmed = preparation_renewal(matched);
        let zero = preparation_renewal(0);
        let one = preparation_renewal(1);
        let two = preparation_renewal(2);
        assert(confirmed == (matched == 1) && !zero && one && !two); // checks control_preparation_renewal_rule with control_preparation_client::linked_preparation_renewal in control_preparation::renewal_requires_one_match
    }

    pub fn linked_preparation_release() {
        let plan = preparation_release();
        assert(plan.0@ == "$unset"@ && plan.1@ == "preparation"@ && plan.2@ == ""@); // checks preparation_release_rule with control_preparation_client::linked_preparation_release in control_preparation::release_unsets_just_the_preparation
    }
}
