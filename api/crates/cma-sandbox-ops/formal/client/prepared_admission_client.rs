use cma_sandbox_ops::agent_worker::prepared_admission_rules::{
    prepared_attachment_deferred, prepared_owner_agent_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_prepared_owner_agent_rule() {
    let original = prepared_owner_agent_matches("agent", "agent");
    let other = prepared_owner_agent_matches("other", "agent");
    assert(original && !other); // checks prepared_owner_agent_rule with check_prepared_owner_agent_rule in prepared_connection::prepared_attachment_records_the_original_effect_order
}

pub fn check_prepared_attachment_deferred_rule() {
    let managed = prepared_attachment_deferred(true, false);
    let settings = prepared_attachment_deferred(false, true);
    let clear = prepared_attachment_deferred(false, false);
    assert(managed && settings && !clear); // checks prepared_attachment_deferred_rule with check_prepared_attachment_deferred_rule in prepared_connection::prepared_attachment_records_the_original_effect_order
}

}
