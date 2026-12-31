verus! {

pub open spec fn orphan_parent_rule(owner: &str, observed_owner: Option<&str>, result: OrphanParent) -> bool {
    &&& (result is Missing <==> observed_owner is None)
    &&& (result is Present <==> (observed_owner matches Some(actual) && actual@ == owner@))
    &&& (result is ForeignOwner <==> (observed_owner matches Some(actual) && actual@ != owner@))
}

pub open spec fn orphan_revision_rule(revision: i64, result: Option<i64>) -> bool {
    &&& (result is None <==> revision as int + 1 > i64::MAX)
    &&& (result matches Some(next) ==> next as int - revision as int == 1)
}

}
