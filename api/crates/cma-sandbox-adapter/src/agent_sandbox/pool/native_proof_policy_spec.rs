verus! {

pub open spec fn native_home_claim_matches_rule(
    requested: &str, desired: &str, claimed_uid: Option<&str>, retained_uid: &str, result: bool,
) -> bool {
    result <==> requested@ == desired@ && claimed_uid.is_some() && claimed_uid.unwrap()@ == retained_uid@
}

pub open spec fn native_home_resource_revision_rule<'a>(
    deleting: bool,
    uid: Option<&'a str>,
    version: Option<&'a str>,
    result: Option<(&'a str, &'a str)>,
) -> bool {
    result == if !deleting
        && uid.is_some() && uid.unwrap()@.len() > 0
        && version.is_some() && version.unwrap()@.len() > 0 {
        Some((uid.unwrap(), version.unwrap()))
    } else {
        None
    }
}

pub open spec fn native_home_revision_reusable_rule(
    current: Option<NativeRevisionView<'_>>,
    prior: Option<NativeRevisionView<'_>>,
    result: bool,
) -> bool {
    result <==> match (current, prior) {
        (Some(current), Some(prior)) => {
            &&& current.claim.0@ == prior.claim.0@
            &&& current.claim.1@ == prior.claim.1@
            &&& current.member.0@ == prior.member.0@
            &&& current.member.1@ == prior.member.1@
            &&& current.volume.0@ == prior.volume.0@
            &&& current.volume.1@ == prior.volume.1@
        }
        _ => false,
    }
}

}
