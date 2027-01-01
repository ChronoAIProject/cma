verus! {

pub open spec fn accepted_recovery_owner_rule(
    owner: RecoveryOwner, expected_subject: &str, observed: OwnerCreation, requested: OwnerCreation, allowed: bool,
) -> bool {
    let original_creation = (observed.key@, observed.fingerprint@) == (requested.key@, requested.fingerprint@);
    let original_person = owner matches RecoveryOwner::Person(subject) && subject@ == expected_subject@;
    allowed == (original_person && original_creation)
}

}
