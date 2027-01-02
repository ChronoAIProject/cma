use cma_operation_runner::fenced_timeout::turn_record_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_same_turn_receipt<'a, R, F: Fn(&'a R, &'a R) -> bool>(
    original: ReceiptReadback<'a, R>, observed: ReceiptReadback<'a, R>, equal: F,
)
    requires receipt_readback_answers(&original, &observed, equal),
{
    let ghost first = original;
    let ghost second = observed;
    let same = same_turn_receipt(original, observed, equal);
    let ghost exact = first.admitted@ == second.admitted@ && first.order == second.order
        && first.cursor == second.cursor && *first.record == *second.record;
    assert(same <==> exact); // checks receipt_readback_rule with turn_record_client::check_same_turn_receipt in fenced_timeout::turn_record::receipt_preserves_every_observation_and_complete_record
}

pub fn check_same_turn_command<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    original: CommandReadback<'a, C>, observed: CommandReadback<'a, C>, equal: F,
)
    requires command_readback_answers(&original, &observed, equal),
{
    let ghost first = original;
    let ghost second = observed;
    let same = same_turn_command(original, observed, equal);
    let ghost exact = first.key@ == second.key@ && first.revision == second.revision
        && first.target == second.target && *first.record == *second.record;
    assert(same <==> exact); // checks command_readback_rule with turn_record_client::check_same_turn_command in fenced_timeout::turn_record::command_preserves_the_lease_edit_and_work
}

proof fn same_receipt_has_one_answer<'a, R, F: Fn(&'a R, &'a R) -> bool>(
    original: &ReceiptReadback<'a, R>, observed: &ReceiptReadback<'a, R>, equal: F, first: bool, second: bool,
)
    requires
        receipt_readback_answers(original, observed, equal),
        receipt_readback_rule(original, observed, equal, first),
        receipt_readback_rule(original, observed, equal, second),
    ensures first == second,
{
}

proof fn same_command_has_one_answer<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    original: &CommandReadback<'a, C>, observed: &CommandReadback<'a, C>, equal: F, first: bool, second: bool,
)
    requires
        command_readback_answers(original, observed, equal),
        command_readback_rule(original, observed, equal, first),
        command_readback_rule(original, observed, equal, second),
    ensures first == second,
{
}

}
