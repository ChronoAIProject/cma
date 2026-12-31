verus! {

pub open spec fn active_certificate_prepared_leaves_rule(
    retained: Option<(bool, &[u8])>, scanned: &[u8], action: PreparedActiveProof,
) -> bool {
    &&& (action is Publish) == (retained is None)
    &&& (action is Retain) == (retained matches Some((generic, bytes)) && generic && bytes@ == scanned@)
    &&& (action is Conflict) == (retained matches Some((generic, bytes)) && (!generic || bytes@ != scanned@))
}

}
