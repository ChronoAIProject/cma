verus! {

pub open spec fn checkpoint_uid_rule(
    retained: Option<&str>, observed: &str, result: CheckpointUid<'_>,
) -> bool {
    match result {
        CheckpointUid::Conflict => retained.is_some() && retained->Some_0@ != observed@,
        CheckpointUid::Keep => retained.is_some() && retained->Some_0@ == observed@,
        CheckpointUid::Record(uid) => retained.is_none() && uid@ == observed@,
    }
}

pub open spec fn owner_reference_matches(
    owner: (&str, &str, &str, &str), version: &str, kind: &str, name: &str,
) -> bool {
    owner.0@ == version@ && owner.1@ == kind@ && owner.2@ == name@ && owner.3@.len() > 0
}

pub open spec fn owner_reference_uid_rule(
    owners: Seq<(&str, &str, &str, &str)>, version: &str, kind: &str, name: &str,
    result: Option<&str>,
) -> bool {
    &&& result.is_none() <==> (forall |i: int| 0 <= i < owners.len()
            ==> !owner_reference_matches(#[trigger] owners[i], version, kind, name))
    &&& (result.is_some() ==> result->Some_0@.len() > 0)
    &&& forall |i: int| 0 <= i < owners.len()
            && owner_reference_matches(#[trigger] owners[i], version, kind, name)
            && (forall |j: int| 0 <= j < i ==> !owner_reference_matches(#[trigger] owners[j], version, kind, name))
            ==> result.is_some() && result->Some_0@ == owners[i].3@
}

}
