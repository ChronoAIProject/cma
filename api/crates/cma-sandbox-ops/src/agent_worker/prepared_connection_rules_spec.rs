verus! {

pub open spec fn selected_connection_prefix<'a>(
    members: Seq<Option<&'a str>>, fallback: &'a str, count: nat,
) -> Seq<(usize, &'a str)>
    decreases count
{
    if count == 0 {
        Seq::empty()
    } else {
        let prior = selected_connection_prefix(members, fallback, (count - 1) as nat);
        let source = (count - 1) as usize;
        let conversation = match members[source as int] {
            Some(stored) => stored,
            None => fallback,
        };
        if conversation@.len() == 0 { prior } else { prior.push((source, conversation)) }
    }
}

pub open spec fn prepared_connection_targets_rule<'a>(
    members: Seq<Option<&'a str>>, fallback: &'a str, result: Seq<(usize, &'a str)>,
) -> bool {
    result == selected_connection_prefix(members, fallback, members.len())
}

}

verus! {

pub open spec fn prepared_connection_identity_rule(
    observed: PreparedConnectionIdentity<'_>, target: PreparedConnectionIdentity<'_>, result: bool,
) -> bool {
    result <==> (observed.sandbox@, observed.conversation@, observed.generation)
        == (target.sandbox@, target.conversation@, target.generation)
}

pub open spec fn prepared_connection_fence_rule(published: Option<u64>, original: u64, result: bool) -> bool {
    (result ==> published is Some && published.unwrap() > original)
        && (published is Some && published.unwrap() > original ==> result)
}

}
