verus! {

pub open spec fn profile_manage_rule<E>(observed: Result<(), E>, result: bool) -> bool {
    result <==> observed is Ok
}

pub open spec fn generated_profile_id(id: Seq<u8>, prefix: Seq<u8>) -> bool {
    &&& id.len() == prefix.len() + 32
    &&& id.take(prefix.len() as int) == prefix
    &&& forall|i: int| prefix.len() <= i < id.len() ==> {
        let byte = #[trigger] id[i];
        48 <= byte <= 57 || 97 <= byte <= 102
    }
}

pub open spec fn profile_generated_id_rule(id: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result <==> generated_profile_id(id, prefix)
}

pub open spec fn profile_revision_id_rule(id: Seq<u8>, prefix: Seq<u8>, reserved: Seq<u8>, result: bool) -> bool {
    result <==> id == reserved || generated_profile_id(id, prefix)
}

pub open spec fn agent_profile_owned_rule(owner: &str, caller: &str, internal: bool, result: bool) -> bool {
    result <==> owner@ == caller@ && !internal
}

pub open spec fn agent_profile_revision_rule(
    owner: &str, caller: &str, uses_sandboxes: bool, public: bool, retired: bool,
    internal: bool, result: bool,
) -> bool {
    result <==> !internal && (owner@ == caller@ || (uses_sandboxes && public && !retired))
}

pub open spec fn profile_lookup_rule<T,E>(observed: Result<Option<T>,E>, result: Result<T,ProfileLookupError<E>>) -> bool {
    &&& (result is Ok <==> observed is Ok && observed->Ok_0.is_some())
    &&& (result is Ok ==> result->Ok_0 == observed->Ok_0.unwrap())
    &&& (result == Err(ProfileLookupError::Missing) <==> observed is Ok && observed->Ok_0.is_none())
    &&& (observed is Err ==> result == Err(ProfileLookupError::Store(observed->Err_0)))
}

pub open spec fn profile_first_revision_rule<T>(items: Seq<T>, result: Option<T>) -> bool {
    &&& (result.is_some() <==> items.len() > 0)
    &&& (result.is_some() ==> result.unwrap() == items[0])
}

pub open spec fn profile_view_parts_rule<T,R,E>(profile: T, revision: Result<Option<R>,E>, result: Result<(T,Option<R>),E>) -> bool {
    &&& (revision is Err ==> result == Err(revision->Err_0))
    &&& (revision is Ok ==> result == Ok((profile, revision->Ok_0)))
}

pub open spec fn profile_draft_rule<T>(
    submitted_version: u64, name: Option<T>, description: Option<T>, old_name: T, old_description: T,
    result: Option<(u64,T,T)>,
) -> bool {
    &&& (result.is_some() <==> submitted_version < u64::MAX)
    &&& (result.is_some() ==> result.unwrap().0 as int == submitted_version as int + 1)
    &&& (result.is_some() && name.is_some() ==> result.unwrap().1 == name.unwrap())
    &&& (result.is_some() && name.is_none() ==> result.unwrap().1 == old_name)
    &&& (result.is_some() && description.is_some() ==> result.unwrap().2 == description.unwrap())
    &&& (result.is_some() && description.is_none() ==> result.unwrap().2 == old_description)
}

pub open spec fn profile_query_rule<T,E>(query: Result<T,E>, result: Option<T>) -> bool {
    &&& (result.is_some() <==> query is Ok)
    &&& (result.is_some() ==> result.unwrap() == query->Ok_0)
}

}
