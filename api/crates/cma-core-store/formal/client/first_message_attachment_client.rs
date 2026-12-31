use cma_core_store::trigger_first_messages::attachment::rules::*;
use vstd::prelude::*;

verus! {

fn a_bound_message_gets_no_second_command() {
    use AttachmentStep::{Bind, Nothing, Prove};
    let silent = attachment_step(false, false);
    let bound = attachment_step(true, true);
    let new = attachment_step(true, false);
    assert(silent == Nothing && bound == Prove && new == Bind); // checks attachment_step_rule with first_message_attachment_client::a_bound_message_gets_no_second_command in trigger_first_message_attachment::a_bound_message_is_only_proved_again
}

fn a_later_startup_binds_nothing(started: u64)
    requires started < u64::MAX,
{
    let own = same_startup(Some(started), Some(started));
    let later = same_startup(Some((started + 1) as u64), Some(started));
    let ended = same_startup(None, Some(started));
    let unexpected = same_startup(Some(started), None);
    let neither = same_startup(None, None);
    assert(own && !later && !ended && !unexpected && neither); // checks attachment_startup_rule with first_message_attachment_client::a_later_startup_binds_nothing in trigger_first_message_attachment::only_the_startup_of_the_admission_is_bound
}

fn the_last_revision_has_no_next(current: i64)
    requires current < i64::MAX,
{
    let next = next_launch_revision(current);
    let last = next_launch_revision(i64::MAX);
    assert(next == Some((current + 1) as i64) && last is None); // checks attachment_revision_rule with first_message_attachment_client::the_last_revision_has_no_next in trigger_first_message_attachment::a_launch_names_its_binding_at_the_next_revision
}

} // verus!
