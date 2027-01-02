verus! {

pub open spec fn ingress_scope_rule(stored_owner: Option<&str>, stored_scope: IngressScope<'_>, owner: &str, scope: &str, key: &str, matched: bool) -> bool {
    matched <==> {
        &&& stored_owner matches Some(actual) && actual@ == owner@
        &&& ((stored_scope matches IngressScope::Scoped(Some(actual)) && actual@ == scope@)
            || (stored_scope matches IngressScope::Legacy(Some(actual)) && actual@ == key@))
    }
}

}
