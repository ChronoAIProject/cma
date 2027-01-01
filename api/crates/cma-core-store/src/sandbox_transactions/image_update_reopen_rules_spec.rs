verus! {

pub open spec fn first_update_agent_rule(ids: Seq<&str>, id: &str, position: Option<usize>) -> bool {
    match position {
        Some(position) => position < ids.len() && ids[position as int]@ == id@
            && forall |i: int| 0 <= i < position ==> (#[trigger] ids[i])@ != id@,
        None => forall |i: int| 0 <= i < ids.len() ==> (#[trigger] ids[i])@ != id@,
    }
}

pub open spec fn update_attachment_rule(
    update: ReopeningUpdate<'_>, agent: (&str, &str), sandbox: (&str, &str), answer: AnsweredAgent<'_>,
    reopened: ReopenedAgent<'_>, generation: u64, admitted: bool,
) -> bool {
    admitted == (update.held_kind is UpdateSandboxImage && update.held_operation@ == update.operation@
        && answer.fence == update.fence && own_attachment_rule(agent, sandbox, answer, reopened, generation, true))
}

#[verifier::prophetic]
pub open spec fn reopened_credential_ready<F: Fn(ReviveCredentialCheck) -> bool, U: FnOnce() -> bool>(
    stored: (&str, &str), expected: (&str, &str), custody: F, unchanged: U,
) -> bool {
    &&& revive_observations_ready(stored, expected, custody)
    &&& retained_revive_credential_rule(stored, expected, custody, true) ==>
        unchanged.requires(()) && !(unchanged.ensures((), true) && unchanged.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn reopened_credential_rule<A, F: Fn(ReviveCredentialCheck) -> bool, U: FnOnce() -> bool>(
    stored: (&str, &str), expected: (&str, &str), custody: F, unchanged: U, pending: Option<A>, kept: bool,
) -> bool {
    kept == (retained_revive_credential_rule(stored, expected, custody, true)
        && unchanged.ensures((), true) && pending is None)
}

}
