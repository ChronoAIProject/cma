verus! {

pub open spec fn github_choice_matches_result(catalog:&str, actual:Option<&str>, allowed:bool, result:bool) -> bool {
    result == (allowed && actual is Some && actual->0@ == catalog@)
}

pub open spec fn github_choice_admission_result(count:usize, observations:&[bool], result:GitHubChoiceAdmission) -> bool {
    let exact = observations@.len() == count
        && forall|i:int| 0 <= i < observations@.len() ==> #[trigger] observations@[i];
    &&& (result is LimitExceeded) == (count > 12)
    &&& (result is Unavailable) == (count <= 12 && !exact)
    &&& (result is Read) == (count <= 12 && exact)
}

pub open spec fn github_inventory_state_result(listed:Option<bool>, detail:GitHubEvidenceState, result:GitHubEvidenceState) -> bool {
    let inactive = listed == Some(false) || detail is Inactive;
    let active = listed == Some(true) && detail is Active;
    &&& (result is Inactive) == inactive
    &&& (result is Active) == active
    &&& (result is Unknown) == (!inactive && !active)
}

pub open spec fn github_account_observation_result(requested:bool, catalog_valid:bool,
    state:GitHubEvidenceState, result:bool) -> bool
{
    result == (requested && catalog_valid && state is Active)
}

pub open spec fn github_choice_source_result(personal:bool, organization:bool, result:GitHubChoiceSource) -> bool {
    &&& (result is Personal) == personal
    &&& (result is Organization) == (!personal && organization)
    &&& (result is Unknown) == (!personal && !organization)
}

pub open spec fn github_inventory_credential_result(credential: Option<&str>, before_deadline: bool,
    result: Option<&str>) -> bool {
    &&& (result is Some) == (credential is Some && before_deadline)
    &&& result is Some ==> result->0@ == credential->0@
}
}
