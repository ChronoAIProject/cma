verus! {

pub open spec fn restore_replacement_rule(
    evidence: SandboxHomeRestoreEvidenceKind, attested: Option<&str>,
    observed: Option<&str>, result: bool,
) -> bool {
    let bound_to_generation = attested is Some && observed is Some
        && attested->0@ == observed->0@;
    !result == ((evidence is Present || evidence is Unbound) && !bound_to_generation)
}

pub open spec fn revive_restore_pin_result(
    restore: Option<(&str, bool)>, operation: &str, blocked: bool,
) -> bool {
    blocked <==> (restore matches Some((owner, completed)) && (!completed || owner@ == operation@))
}

}
