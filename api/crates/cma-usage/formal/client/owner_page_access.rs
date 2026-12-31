use cma_usage::{sandbox_metrics::{authorized_owner_page, OwnerQuery}, QueryRefusal};
use vstd::prelude::*;

verus! {

fn check_owner_page_access(query: &OwnerQuery) {
    let denied = authorized_owner_page(false, query);
    assert(denied == Err(QueryRefusal::Forbidden)); // checks authorized_owner_page_rule as export_authorized_owner_page with check_owner_page_access in owner_page_access::checks_scope_before_owner_query
    let allowed = authorized_owner_page(true, query);
    assert(allowed != Err(QueryRefusal::Forbidden));
}
}
