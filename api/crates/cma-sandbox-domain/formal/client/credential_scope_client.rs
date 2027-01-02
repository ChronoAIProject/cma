use cma_sandbox_domain::credential_scope::*;
use vstd::prelude::*;

verus! {

fn original_connection(_: ()) -> (connection: Option<&'static u64>)
    ensures connection == Some(&41u64),
{
    Some(&41u64)
}

fn missing_connection(_: ()) -> (connection: Option<&'static u64>)
    ensures connection is None,
{
    None
}

pub fn installed_scope_can_remove_an_original_connection() {
    proof {
        assert(original_connection.ensures(((),), Some(&41u64)));
        assert(missing_connection.ensures(((),), None));
        assert(one_scope_fallback_answer(original_connection));
        assert(one_scope_fallback_answer(missing_connection));
    }
    let installed = selected_scope_connection(Some(Some(&17u64)), original_connection);
    let removed = selected_scope_connection(Some(None), original_connection);
    let inherited = selected_scope_connection(None, original_connection);
    let absent = selected_scope_connection(None, missing_connection);
    assert(installed == Some(&17u64) && removed is None && inherited == Some(&41u64) && absent is None); // checks selected_scope_connection_result with credential_scope_client::installed_scope_can_remove_an_original_connection in credential_scope_cases::installed_scope_can_remove_an_original_connection
}

fn original_floor(_: ()) -> (floor: Option<u64>)
    ensures floor == Some(23),
{
    Some(23)
}

fn missing_floor(_: ()) -> (floor: Option<u64>)
    ensures floor is None,
{
    None
}

pub fn installed_floor_takes_priority_over_the_original_grant() {
    proof {
        assert(original_floor.ensures(((),), Some(23u64)));
        assert(missing_floor.ensures(((),), None));
        assert(one_scope_fallback_answer(original_floor));
        assert(one_scope_fallback_answer(missing_floor));
    }
    let installed = scope_generation_floor(Some(17), original_floor);
    let zero = scope_generation_floor(Some(0), original_floor);
    let inherited = scope_generation_floor(None, original_floor);
    let absent = scope_generation_floor(None, missing_floor);
    assert(installed == 17 && zero == 0 && inherited == 23 && absent == 0); // checks scope_generation_floor_result with credential_scope_client::installed_floor_takes_priority_over_the_original_grant in credential_scope_cases::installed_floor_takes_priority_over_the_original_grant
}

proof fn selected_scope_connection_has_one_answer<'a, Connection, Initial: FnOnce(()) -> Option<&'a Connection>>(
    scope: Option<Option<&'a Connection>>, initial: Initial,
    one: Option<&'a Connection>, other: Option<&'a Connection>,
)
    requires
        scope.is_none() ==> one_scope_fallback_answer(initial),
        selected_scope_connection_result(scope, initial, one),
        selected_scope_connection_result(scope, initial, other),
    ensures one == other,
{
}

proof fn scope_generation_floor_has_one_answer<Last: FnOnce(()) -> Option<u64>>(
    scope: Option<u64>, last_grant: Last, one: u64, other: u64,
)
    requires
        scope.is_none() ==> one_scope_fallback_answer(last_grant),
        scope_generation_floor_result(scope, last_grant, one),
        scope_generation_floor_result(scope, last_grant, other),
    ensures one == other,
{
}

}
