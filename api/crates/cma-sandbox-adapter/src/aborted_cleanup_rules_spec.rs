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
    match result {
        None => forall |i: int| 0 <= i < owners.len()
                    ==> !owner_reference_matches(#[trigger] owners[i], version, kind, name),
        Some(uid) => exists |i: int| 0 <= i < owners.len()
            && owner_reference_matches(#[trigger] owners[i], version, kind, name)
            && owners[i].3@ == uid@
            && forall |j: int| 0 <= j < i ==> !owner_reference_matches(#[trigger] owners[j], version, kind, name),
    }
}

}
