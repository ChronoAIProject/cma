verus! {
    pub open spec fn preparation_available_rule(plan: PreparationAvailability) -> bool {
        &&& plan.queued.0@ == "queued"@ && plan.queued.1
        &&& plan.either@ == "$or"@
        &&& plan.missing.0@ == "preparation"@ && plan.missing.1@ == "$exists"@ && !plan.missing.2
        &&& plan.expiry.0@ == "$expr"@ && plan.expiry.1@ == "$lte"@
        &&& plan.expiry.2@ == "$preparation.until"@ && plan.expiry.3@ == "$$NOW"@
    }

    pub open spec fn preparation_lease_rule(attempt: &str, plan: PreparationLease<'_>) -> bool {
        &&& plan.set@ == "$set"@ && plan.preparation@ == "preparation"@
        &&& plan.attempt.0@ == "attempt"@ && plan.attempt.1@ == "$literal"@ && plan.attempt.2@ == attempt@
        &&& plan.expiry.0@ == "until"@ && plan.expiry.1@ == "$add"@
        &&& plan.expiry.2@ == "$$NOW"@ && plan.expiry.3 == 15_000
    }

    pub open spec fn held_preparation_rule(
        command_id: &str, attempt: Option<&str>, held: HeldPreparation<'_>,
    ) -> bool {
        &&& held.command_id@ == command_id@
        &&& held.revision == 1
        &&& held.queued
        &&& held.id_field@ == "_id"@
        &&& held.revision_field@ == "revision"@
        &&& held.queued_field@ == "queued"@
        &&& held.attempt_field@ == "preparation.attempt"@
        &&& held.missing.0@ == "preparation"@ && held.missing.1@ == "$exists"@ && !held.missing.2
        &&& held.expiry.0@ == "$expr"@ && held.expiry.1@ == "$gt"@
        &&& held.expiry.2@ == "$preparation.until"@ && held.expiry.3@ == "$$NOW"@
        &&& match held.authority {
            PreparationAuthority::Unreserved => attempt is None,
            PreparationAuthority::LiveAttempt(holder) => attempt == Some(holder),
        }
    }
}
