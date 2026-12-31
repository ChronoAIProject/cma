use cma_sandbox_ops::title_prepared::title_custody_payload;
use vstd::prelude::*;

verus! {
pub fn check_title_custody_payload_rule<T>(current: bool, value: T) {
    let ghost original = value;
    let released = title_custody_payload(current, value);
    let admitted = title_custody_payload(true, 41_u64);
    let withheld = title_custody_payload(false, 83_u64);
    let ghost exact = if current { Some(original) } else { None };
    assert(released == exact && admitted == Some(41_u64) && withheld.is_none()); // checks title_custody_payload_rule with title_prepared_client::check_title_custody_payload_rule in title_prepared::title_dispatch_checks_original_custody_around_the_send
}
}
