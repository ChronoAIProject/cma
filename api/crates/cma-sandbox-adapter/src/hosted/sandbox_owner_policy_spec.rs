verus! {

pub open spec fn sandbox_owner_identity_rule(
    expected: SandboxOwnerIdentity, observed: SandboxOwnerIdentity, matches: bool,
) -> bool {
    matches <==> (
        expected.handle@ == observed.handle@
        && expected.sandbox@ == observed.sandbox@
        && expected.generation == observed.generation
        && expected.home@ == observed.home@
        && expected.boot@ == observed.boot@
    )
}

pub open spec fn sandbox_owner_scope_rule(
    expected: &str, observed: Option<&str>, matches: bool,
) -> bool {
    matches <==> (observed is Some && observed->Some_0@ == expected@)
}

}
