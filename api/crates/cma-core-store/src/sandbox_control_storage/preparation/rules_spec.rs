verus! {
    pub open spec fn held_preparation_rule(
        command_id: &str, attempt: Option<&str>, held: HeldPreparation<'_>,
    ) -> bool {
        &&& held.command_id@ == command_id@
        &&& held.revision == 1
        &&& held.queued
        &&& match held.authority {
            PreparationAuthority::Unreserved => attempt is None,
            PreparationAuthority::LiveAttempt(holder) => attempt == Some(holder),
        }
    }
}
