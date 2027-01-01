use cma_sandbox_adapter::hosted_permission_retention_policy::*;
use vstd::prelude::*;

verus! {

pub fn intent(intent: PermissionIntent) {
    let actual = permission_intent_code(intent);
    let allow = permission_intent_code(PermissionIntent::Allow);
    let deny = permission_intent_code(PermissionIntent::Deny);
    let abort = permission_intent_code(PermissionIntent::Abort);
    assert(actual == match intent { PermissionIntent::Allow => 1u8, PermissionIntent::Deny => 2u8, PermissionIntent::Abort => 3u8 } && allow == 1 && deny == 2 && abort == 3); // checks permission_intent_code_rule with permission_retention_policy::intent in permission_retention_policy::original_scope_selection_and_capacity
}

pub fn selected(code: u8) {
    let result = permission_is_selected(code);
    let pending = permission_is_selected(0);
    let allow = permission_is_selected(1);
    let abort = permission_is_selected(3);
    assert(result == (code != 0) && !pending && allow && abort); // checks permission_selected_rule with permission_retention_policy::selected in permission_retention_policy::original_scope_selection_and_capacity
}

pub fn finish(active: bool, matching: Option<bool>) {
    let actual = permission_finish_allowed(active, matching);
    let inactive = permission_finish_allowed(false,None);
    let foreign = permission_finish_allowed(true,Some(false));
    let exact = permission_finish_allowed(true,Some(true));
    assert(actual == (!active || matching == Some(true)) && inactive && !foreign && exact); // checks permission_finish_scope_rule with permission_retention_policy::finish in permission_retention_policy::original_scope_selection_and_capacity
}

pub fn capacity(entries: usize, limit: usize) {
    let actual = permission_table_available(entries,limit);
    let last = permission_table_available(127,128);
    let full = permission_table_available(128,128);
    assert(actual == (entries != limit) && last && !full); // checks permission_table_capacity_rule with permission_retention_policy::capacity in permission_retention_policy::original_scope_selection_and_capacity
}

pub fn choice_rank(code: u8, choice: PermissionChoice) {
    use PermissionChoice::*;
    let actual = permission_choice_rank(code,choice);
    let allow_once = permission_choice_rank(1,AllowOnce);
    let allow_always = permission_choice_rank(1,AllowAlways);
    let deny_once = permission_choice_rank(2,RejectOnce);
    let deny_always = permission_choice_rank(2,RejectAlways);
    let cancelled = permission_choice_rank(3,AllowOnce);
    let wrong = permission_choice_rank(1,RejectOnce);
    let ghost expected = match (code,choice) { (1,AllowOnce)|(2,RejectOnce)=>Some(0u8), (1,AllowAlways)|(2,RejectAlways)=>Some(1u8), _=>None };
    assert(actual == expected && allow_once == Some(0) && allow_always == Some(1) && deny_once == Some(0) && deny_always == Some(1) && cancelled is None && wrong is None); // checks permission_choice_rank_rule with permission_retention_policy::choice_rank in permission_retention_policy::permission_reply_prefers_once_then_first_matching_option
}

pub fn choice(code: u8, rows: &[PermissionChoice]) {
    use PermissionChoice::*;
    let actual = permission_choice_index(code,rows);
    let allow = permission_choice_index(1,&[AllowAlways,RejectOnce,AllowOnce,AllowOnce]);
    let deny = permission_choice_index(2,&[RejectAlways,AllowOnce,RejectOnce,RejectOnce]);
    let cancelled = permission_choice_index(3,&[AllowOnce,RejectOnce]);
    let missing = permission_choice_index(1,&[RejectOnce,Other]);
    assert((match actual { // checks permission_choice_index_rule with permission_retention_policy::choice in permission_retention_policy::permission_reply_prefers_once_then_first_matching_option
        None => forall |i: int| 0 <= i < rows@.len() ==> permission_choice_rank_view(code,rows@[i]) is None,
        Some(index) => index < rows@.len() && permission_choice_rank_view(code,rows@[index as int]) is Some
            && forall |i: int| 0 <= i < rows@.len() && permission_choice_rank_view(code,rows@[i]) is Some ==>
                permission_choice_rank_view(code,rows@[index as int])->Some_0 < permission_choice_rank_view(code,rows@[i])->Some_0
                || permission_choice_rank_view(code,rows@[index as int])->Some_0 == permission_choice_rank_view(code,rows@[i])->Some_0 && index <= i,
    }) && allow == Some(2) && deny == Some(2) && cancelled is None && missing is None);
}

pub fn call_bytes(shape: PermissionCallShape) {
    use PermissionCallShape::*;
    let actual = permission_call_bytes(shape);
    let last = permission_call_bytes(Text(256));
    let excess = permission_call_bytes(Text(257));
    let number = permission_call_bytes(Number);
    let other = permission_call_bytes(Other);
    assert((match shape { // checks permission_call_bytes_rule with permission_retention_policy::call_bytes in permission_retention_policy::keeps_exact_call_shape_and_scope
        Text(length) => actual == if length <= 256 { Some(length) } else { None },
        Number => actual == Some(256),
        Other => actual is None,
    }) && last == Some(256) && excess is None && number == Some(256) && other is None);
}

pub fn scope(retained: &[u8], current: &[u8]) {
    let actual = permission_scope_matches(retained, current);
    let exact = permission_scope_matches(retained, retained);
    let left: [u8; 2] = [3, 7];
    let right: [u8; 2] = [3, 9];
    let short: [u8; 1] = [3];
    let changed = permission_scope_matches(&left, &right);
    let shorter = permission_scope_matches(&left, &short);
    assert(left@[1] == 7 && right@[1] == 9 && left@.len() == 2 && short@.len() == 1);
    assert(actual == (retained@ == current@) && exact && !changed && !shorter); // checks permission_scope_matches_rule with permission_retention_policy::scope in permission_retention_policy::keeps_exact_call_shape_and_scope
}


pub fn table_bytes() {
    let exact = permission_table_bytes(96, 4, 8);
    let overflow = permission_table_bytes(usize::MAX, 1, 8);
    assert(exact == Some(256) && overflow is None); // checks permission_table_bytes_rule with permission_retention_policy::table_bytes in permission_retention_policy::allocation_charges_complete_table_and_option_list
}

pub fn entry_bytes() {
    let options: [usize; 2] = [2, 5];
    let exact = permission_entry_bytes(16, 64, 10, 8, &options);
    let overflow = permission_entry_bytes(usize::MAX, 1, 2, 8, &options);
    proof {
        assert(options@ =~= seq![2usize, 5usize]);
        reveal_with_fuel(permission_option_prefix, 3);
        permission_option_prefix_monotonic(options@, 0, options@.len());
    }
    assert(exact == Some(241) && overflow is None); // checks permission_entry_bytes_rule with permission_retention_policy::entry_bytes in permission_retention_policy::allocation_charges_complete_table_and_option_list
}

}
