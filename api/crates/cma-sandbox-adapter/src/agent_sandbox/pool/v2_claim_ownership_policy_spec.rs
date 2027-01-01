verus! {

pub open spec fn v2_foreign_claim_controller(
    api_version: &str,
    original_uid: &str,
    owner: (&str, &str, &str, Option<bool>),
) -> bool {
    &&& owner.0@ == api_version@
    &&& owner.1@ == "SandboxClaim"@
    &&& owner.2@.len() > 0 && owner.2@ != original_uid@
    &&& owner.3 == Some(true)
}

pub open spec fn v2_no_foreign_controller_prefix(
    api_version: &str,
    original_uid: &str,
    owners: Seq<(&str, &str, &str, Option<bool>)>,
    end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==>
        !v2_foreign_claim_controller(api_version, original_uid, #[trigger] owners[index])
}

pub open spec fn v2_foreign_claim_controller_rule(
    api_version: &str,
    original_uid: &str,
    owners: Seq<(&str, &str, &str, Option<bool>)>,
    result: bool,
) -> bool {
    result <==> exists |index: int| 0 <= index < owners.len()
        && v2_foreign_claim_controller(api_version, original_uid, #[trigger] owners[index])
}

}
