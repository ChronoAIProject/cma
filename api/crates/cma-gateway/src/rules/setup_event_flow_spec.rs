use vstd::prelude::proof;

verus! {

pub open spec fn setup_continuation_reference_rule(reference: Seq<u8>, result: bool) -> bool {
    result <==> super::provider_keys::key_prefix_at(
        reference, 0, seq![b'c', b'm', b'a', b'1', b'.', b'c', b'o', b'n', b't', b'.'],
    )
}

pub open spec fn continuation_binding_rule(
    linked: &str, requested: &str, configured: &str, result: bool,
) -> bool {
    result <==> (linked@ == requested@ && configured@ == requested@)
}

pub open spec fn continuation_route_rule(
    current: ContinuationRoute, retained: ContinuationRoute, result: bool,
) -> bool {
    let current_route = (current.generation, current.agent@, current.worktree@, current.conversation@);
    let retained_route = (retained.generation, retained.agent@, retained.worktree@, retained.conversation@);
    result <==> current_route == retained_route
}

}
