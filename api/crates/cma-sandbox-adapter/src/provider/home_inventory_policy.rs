#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_inventory_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durable_home_volume_identity_rule(volume_id, prior, result)))]
pub fn durable_home_volume_identity(
    volume_id: &str,
    prior: Option<&str>,
) -> Result<(), &'static str> {
    if prior == Some(volume_id) {
        Err("durable home inventory repeats an identity")
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durable_home_cursor_rule(cursor, prior, result)))]
pub fn durable_home_cursor<'a>(
    cursor: Option<&'a str>,
    prior: Option<&str>,
) -> Result<Option<&'a str>, &'static str> {
    let Some(cursor) = cursor else {
        return Ok(None);
    };
    if cursor.is_empty() {
        return Ok(None);
    }
    if prior == Some(cursor) {
        return Err("durable home inventory did not advance");
    }
    Ok(Some(cursor))
}
