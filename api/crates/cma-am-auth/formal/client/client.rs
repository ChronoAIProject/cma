use cma_am_auth::auth::{
    audit_grant_rule, has_required_grant, required_audit_grant, required_grant_present,
};
use vstd::prelude::*;

verus! {

pub fn check_audit_writer_scope(audit: bool) {
    let required = required_audit_grant(audit);
    assert(required.is_some() == audit); // checks audit_grant_rule as audit-writer-scope with check_audit_writer_scope in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
    assert(audit ==> required.unwrap()@ == "cma:gateway:audit:write"@);
}

proof fn pin_audit_writer_scope() {
    assert(audit_grant_rule(true, Some("cma:gateway:audit:write")));
    assert(!audit_grant_rule(true, None));
    assert(audit_grant_rule(false, None));
    assert(!audit_grant_rule(false, Some("cma:gateway:audit:write")));
}

}

verus! {

pub fn check_required_grant() {
    proof {
        reveal_strlit("record");
        reveal_strlit("record ");
        reveal_strlit("record  ");
        reveal_strlit("Record");
    }
    let empty: [String; 0] = [];
    let names = ["record ".to_owned(), "Record".to_owned(), "record".to_owned()];

    let unrestricted = has_required_grant(&empty, None);
    let missing = has_required_grant(&empty, Some("record"));
    let first = has_required_grant(&names, Some("record "));
    let middle = has_required_grant(&names, Some("Record"));
    let third = has_required_grant(&names, Some("record"));
    let longer = has_required_grant(&names, Some("record  "));
    assert(unrestricted && !missing && first && middle && third && !longer); // checks required_grant_present as exact-required-grant with check_required_grant in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
}

proof fn pin_required_grant_literals() {
    assert(required_grant_present(Seq::<String>::empty(), None, true));
    assert(!required_grant_present(Seq::<String>::empty(), Some("record"), true));
    assert(required_grant_present(Seq::<String>::empty(), Some("record"), false));
}

}
