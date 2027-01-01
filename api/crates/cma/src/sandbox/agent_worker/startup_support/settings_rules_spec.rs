verus! {
pub open spec fn retained_attachment_choice_rule<P, M, E>(
    profile_permission: P, stored: Option<(P, M, E)>, pending: bool, choices: (P, Option<(M, E)>),
) -> bool {
    &&& (stored is None ==> choices.0 == profile_permission)
    &&& (stored is Some ==> choices.0 == stored->Some_0.0)
    &&& (choices.1 is Some <==> stored is Some && !pending)
    &&& (choices.1 is Some ==> choices.1->Some_0 == (stored->Some_0.1, stored->Some_0.2))
}
}
