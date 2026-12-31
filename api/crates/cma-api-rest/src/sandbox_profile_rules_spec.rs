verus! {

pub open spec fn sandbox_availability_rule<A>(requested: Option<A>, fallback: A, result: A) -> bool {
    &&& (requested.is_some() ==> result == requested.unwrap())
    &&& (requested.is_none() ==> result == fallback)
}

pub open spec fn sandbox_draft_rule<T,A>(
    submitted: u64, name: Option<T>, description: Option<T>, old_name: T, old_description: T,
    requested: Option<A>, old: A, result: Option<(u64,T,T,A)>,
) -> bool {
    &&& (result.is_some() <==> submitted < u64::MAX)
    &&& (result.is_some() ==> result.unwrap().0 as int == submitted as int + 1)
    &&& (result.is_some() && name.is_some() ==> result.unwrap().1 == name.unwrap())
    &&& (result.is_some() && name.is_none() ==> result.unwrap().1 == old_name)
    &&& (result.is_some() && description.is_some() ==> result.unwrap().2 == description.unwrap())
    &&& (result.is_some() && description.is_none() ==> result.unwrap().2 == old_description)
    &&& (result.is_some() && requested.is_some() ==> result.unwrap().3 == requested.unwrap())
    &&& (result.is_some() && requested.is_none() ==> result.unwrap().3 == old)
}

}
