use cma_sandbox_adapter::home_inventory_policy::{durable_home_cursor, durable_home_volume_identity};
use vstd::prelude::*;

verus! {

pub fn check_durable_home_volume_identity(volume_id: &str, prior: Option<&str>) {
    let result = durable_home_volume_identity(volume_id, prior);
    assert((result is Ok) == (prior is None || prior->Some_0@ != volume_id@) // checks durable_home_volume_identity_rule with check_durable_home_volume_identity in durable_home_page_refusals_preserve_the_previous_checkpoint
        && (result is Err ==> result->Err_0@ == "durable home inventory repeats an identity"@));
    proof { reveal_strlit("volume"); reveal_strlit("other"); }
    let first = durable_home_volume_identity("volume", None);
    let distinct = durable_home_volume_identity("volume", Some("other"));
    let duplicate = durable_home_volume_identity("volume", Some("volume"));
    assert(first is Ok && distinct is Ok && duplicate is Err);
}

pub fn check_durable_home_cursor(cursor: Option<&str>, prior: Option<&str>) {
    let result = durable_home_cursor(cursor, prior);
    let ghost continues = cursor is Some && cursor->Some_0@.len() > 0;
    let ghost repeated = cursor is Some && prior is Some && cursor->Some_0@ == prior->Some_0@;
    assert((result is Err) == (continues && repeated) // checks durable_home_cursor_rule with check_durable_home_cursor in durable_home_page_refusals_preserve_the_previous_checkpoint
        && (result is Err ==> result->Err_0@ == "durable home inventory did not advance"@)
        && (!continues ==> result == Ok(None))
        && (continues && !repeated ==> result == Ok(cursor)));
    proof { reveal_strlit(""); reveal_strlit("opaque"); reveal_strlit("other"); }
    let absent = durable_home_cursor(None, Some("opaque"));
    let empty = durable_home_cursor(Some(""), Some(""));
    let fresh = durable_home_cursor(Some("opaque"), None);
    let different = durable_home_cursor(Some("opaque"), Some("other"));
    let replay = durable_home_cursor(Some("opaque"), Some("opaque"));
    assert(absent == Ok(None) && empty == Ok(None) && fresh == Ok(Some("opaque"))
        && different == Ok(Some("opaque")) && replay is Err);
}

}
