use cma_runtime::retirement_walk::*;
use vstd::prelude::*;

verus! {

pub fn check_following_table(kind: Kind) {
    let result = following_table(kind);
    let ok = following_table(Kind::Operations);
    let no = following_table(Kind::Processes);
    assert(ok is Some && ok->Some_0 is Authority && no is None && (kind is Scopes ==> result is Some && result->Some_0 is Processes)); // checks following_table_rule with retirement_walk_client::check_following_table in retirement_walk::retirement_walk_boundaries
}

pub fn check_finish_inventory(kind: Kind, more: bool) {
    let result = finish_inventory(kind, more);
    let ok = finish_inventory(Kind::Processes, false);
    let no = finish_inventory(Kind::Processes, true);
    assert(ok && !no && (result <==> (kind is Processes && !more))); // checks finish_inventory_rule with retirement_walk_client::check_finish_inventory in retirement_walk::retirement_walk_boundaries
}

pub fn check_initial_scope(length: usize) {
    let result = initial_scope(length);
    let ok = initial_scope(0);
    let no = initial_scope(1);
    assert(ok && !no && (result <==> (length < 1))); // checks initial_scope_rule with retirement_walk_client::check_initial_scope in retirement_walk::retirement_walk_boundaries
}

pub fn check_scope_only(kind: Kind) {
    let result = scope_only(kind);
    let ok = scope_only(Kind::Scopes);
    let no = scope_only(Kind::Cleanup);
    assert(ok && !no && (result <==> (kind is Scopes))); // checks scope_only_rule with retirement_walk_client::check_scope_only in retirement_walk::retirement_walk_boundaries
}

pub fn check_authority_present(count: usize) {
    let result = authority_present(count);
    let ok = authority_present(1);
    let no = authority_present(0);
    assert(ok && !no && (result <==> (count > 0))); // checks authority_present_rule with retirement_walk_client::check_authority_present in retirement_walk::retirement_walk_boundaries
}

pub fn check_operation_width(scope: usize, key: usize, identity: usize, record: usize) {
    let result = operation_width(scope, key, identity, record);
    let ok = operation_width(1, 2, 3, 4);
    let no = operation_width(usize::MAX, 1, 1, 1);
    assert(ok == 19usize && no == usize::MAX && (result as int <= scope as int + key + identity + record + 9 && (scope as int + key + identity + record + 9 <= usize::MAX ==> result == scope as int + key + identity + record + 9))); // checks operation_width_rule with retirement_walk_client::check_operation_width in retirement_walk::retirement_walk_boundaries
}

pub fn check_authority_width(scope: usize, key: usize, high: usize, present: usize, first: usize, last: usize) {
    let result = authority_width(scope, key, high, present, first, last);
    let ok = authority_width(1, 2, 3, 4, 5, 6);
    let no = authority_width(usize::MAX, 1, 1, 1, 1, 1);
    assert(ok == 21usize && no == usize::MAX && (result as int <= scope as int + key + high + present + first + last && (scope as int + key + high + present + first + last <= usize::MAX ==> result == scope as int + key + high + present + first + last))); // checks authority_width_rule with retirement_walk_client::check_authority_width in retirement_walk::retirement_walk_boundaries
}

pub fn check_cleanup_width(scope: usize, resource: usize) {
    let result = cleanup_width(scope, resource);
    let ok = cleanup_width(1, 2);
    let no = cleanup_width(usize::MAX, 1);
    assert(ok == 4usize && no == usize::MAX && (result as int <= scope as int + resource + 1 && (scope as int + resource + 1 <= usize::MAX ==> result == scope as int + resource + 1))); // checks cleanup_width_rule with retirement_walk_client::check_cleanup_width in retirement_walk::retirement_walk_boundaries
}

pub fn check_scope_width(scope: usize) {
    let result = scope_width(scope);
    let ok = scope_width(8);
    let no = scope_width(usize::MAX);
    assert(ok == 24usize && no == usize::MAX && (scope <= usize::MAX - 16 ==> result == scope as int + 16)); // checks scope_width_rule with retirement_walk_client::check_scope_width in retirement_walk::retirement_walk_boundaries
}

pub fn check_process_width(scope: usize, agent: usize, cwd: usize, home: usize) {
    let result = process_width(scope, agent, cwd, home);
    let ok = process_width(1, 2, 3, 4);
    let no = process_width(usize::MAX, 1, 1, 1);
    assert(ok == 10usize && no == usize::MAX && (result as int <= scope as int + agent + cwd + home && (scope as int + agent + cwd + home <= usize::MAX ==> result == scope as int + agent + cwd + home))); // checks process_width_rule with retirement_walk_client::check_process_width in retirement_walk::retirement_walk_boundaries
}

pub fn check_cleanup_owner(kind: CleanupKey) {
    let result = cleanup_owner(kind);
    let ok = cleanup_owner(CleanupKey::Home);
    let no = cleanup_owner(CleanupKey::Skill);
    assert(ok && !no && (result <==> (kind is Home || kind is Process || kind is Worktree))); // checks cleanup_owner_rule with retirement_walk_client::check_cleanup_owner in retirement_walk::retirement_walk_boundaries
}

pub fn check_scan_time(elapsed: u128) {
    let result = scan_time(elapsed);
    let ok = scan_time(29999999999);
    let no = scan_time(30000000000);
    assert(ok && !no && (result <==> (elapsed < 30 * 1000000000))); // checks scan_time_rule with retirement_walk_client::check_scan_time in retirement_walk::retirement_walk_boundaries
}

pub fn check_selection_size_limit(length: usize, maximum: usize) {
    let result = selection_size_limit(length, maximum);
    let ok = selection_size_limit(4,4);
    let no = selection_size_limit(5,4);
    assert(ok && !no && (result <==> (!(maximum < length)))); // checks selection_size_limit_rule with retirement_walk_client::check_selection_size_limit in retirement_walk::retirement_walk_boundaries
}

pub fn check_resource_scope(generation: u64, kind: CleanupKey) {
    let result = resource_scope(generation, kind);
    let ok = resource_scope(9, CleanupKey::Skill);
    let no = resource_scope(9, CleanupKey::Home);
    assert(ok == 0u64 && no == 9u64 && ((kind is Skill ==> result == 0) && (!(kind is Skill) ==> result == generation))); // checks resource_scope_rule with retirement_walk_client::check_resource_scope in retirement_walk::retirement_walk_boundaries
}
}
