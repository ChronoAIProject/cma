use layer2_core::sandbox::completed_turn_rules::*;

verus! {

const EXACT: Option<(&str, u64)> = Some(("agent", 7));
const FOREIGN: Option<(&str, u64)> = Some(("foreign", 7));
const WRONG_TURN: Option<(&str, u64)> = Some(("agent", 9));

pub fn check_completed_turn() {
    let observe = |entry: &Option<(&'static str, u64)>| -> (evidence: Option<(&'static str, u64)>)
        ensures evidence == *entry
    { *entry };
    let late: &'static [Option<(&'static str, u64)>] = &[None, FOREIGN, WRONG_TURN, EXACT];
    let early: &'static [Option<(&'static str, u64)>] = &[EXACT, None, FOREIGN, WRONG_TURN];
    let empty: &'static [Option<(&'static str, u64)>] = &[];
    let only_exact: &'static [Option<(&'static str, u64)>] = &[EXACT];
    proof! {
        reveal_strlit("agent");
        assert(EXACT == Some(("agent", 7u64)));
        assert(observe.ensures((&late@[3],), EXACT));
        assert(observe.ensures((&early@[0],), EXACT));
        assert(observe.ensures((&only_exact@[0],), EXACT));
        assert(completion_at(late, observe, "agent", 7, 3));
        assert(completion_at(early, observe, "agent", 7, 0));
        assert(completion_at(only_exact, observe, "agent", 7, 0));
    }
    let closing = completed_turn(Some(7), true, "agent", late, observe);
    let leading = completed_turn(Some(7), true, "agent", early, observe);
    let open = completed_turn(Some(7), false, "agent", only_exact, observe);
    let inactive = completed_turn(None, true, "agent", only_exact, observe);
    let missing = completed_turn(Some(7), true, "agent", empty, observe);
    assert(closing == Some(7) && leading == Some(7) && open is None && inactive is None && missing is None); // checks completed_turn_rule with check_completed_turn in checkpoint_turn::only_the_exact_active_turn_completion_counts_anywhere_in_the_append
}

pub fn refuse_foreign_completion() {
    let observe = |entry: &Option<(&'static str, u64)>| -> (evidence: Option<(&'static str, u64)>)
        ensures evidence == *entry
    { *entry };
    let entries: &'static [Option<(&'static str, u64)>] = &[None, Some(("foreign", 7u64))];
    proof! {
        reveal_strlit("agent");
        reveal_strlit("foreign");
        assert forall |index: int| 0 <= index < entries@.len()
            implies !(#[trigger] completion_at(entries, observe, "agent", 7, index)) by {
            assert(index == 0 || index == 1);
        }
    }
    let foreign = completed_turn(Some(7), true, "agent", entries, observe);
    assert(foreign is None); // checks completed_turn_rule as completed_turn_foreign_agent with refuse_foreign_completion in checkpoint_turn::only_the_exact_active_turn_completion_counts_anywhere_in_the_append definition of sandbox::completed_turn_rules::completed_turn
}

pub fn refuse_other_turn_completion() {
    let observe = |entry: &Option<(&'static str, u64)>| -> (evidence: Option<(&'static str, u64)>)
        ensures evidence == *entry
    { *entry };
    let entries: &'static [Option<(&'static str, u64)>] = &[None, Some(("agent", 9u64))];
    proof! {
        assert forall |index: int| 0 <= index < entries@.len()
            implies !(#[trigger] completion_at(entries, observe, "agent", 7, index)) by {
            assert(index == 0 || index == 1);
        }
    }
    let other_turn = completed_turn(Some(7), true, "agent", entries, observe);
    assert(other_turn is None); // checks completed_turn_rule as completed_turn_other_turn with refuse_other_turn_completion in checkpoint_turn::only_the_exact_active_turn_completion_counts_anywhere_in_the_append definition of sandbox::completed_turn_rules::completed_turn
}

proof fn the_same_completion_result_is_unique<'a, T, F: Fn(&'a T) -> Option<(&'a str, u64)>>(
    active_turn: Option<u64>, closed: bool, agent: &str, entries: &'a [T], observe: F,
    one: Option<u64>, other: Option<u64>,
)
    requires
        completed_turn_rule(active_turn, closed, agent, entries, observe, one),
        completed_turn_rule(active_turn, closed, agent, entries, observe, other),
    ensures one == other,
{
}

} // verus!
