verus! {

pub open spec fn owner_authority_matches(
    policy_revision: u64,
    grant_revision: Option<u64>,
    replay_principal: bool,
    contains_control: bool,
    credential: OwnerCredential,
    accepted: bool,
) -> bool {
    accepted <==> {
        &&& policy_revision > 0
        &&& grant_revision.is_none()
        &&& !replay_principal
        &&& !contains_control
        &&& match credential {
            OwnerCredential::Personal(subject) => subject@.len() > 0,
            OwnerCredential::Api { id, expiry } => {
                &&& crate::rules::lower_hex_rule(id@, true)
                &&& (exists |seconds: u64| expiry == Some(seconds) && seconds > 0)
            }
            OwnerCredential::Unrecognized => false,
        }
    }
}

}
