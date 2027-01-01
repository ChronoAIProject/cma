use cma_core_store::agent_worker_transaction::title_history::rules::*;
use vstd::prelude::*;

verus! {

fn only_one_revision_for_each_entry_continues_the_claim() {
    let span = TitleSpan { after: 3, through: 5, claimed: 7, current: 9 };
    let advanced = advanced_by_entries(span, true);
    let other_first = advanced_by_entries(span, false);
    let extra_revision = advanced_by_entries(TitleSpan { current: 10, ..span }, true);
    let unmoved = advanced_by_entries(TitleSpan { through: 3, current: 7, ..span }, true);
    assert(advanced && !other_first && !extra_revision && !unmoved); // checks title_history_span_rule with title_history_client::only_one_revision_for_each_entry_continues_the_claim in title_history::only_one_revision_for_each_entry_continues_the_claim
}

fn only_a_matching_new_pin_is_taken_over() {
    let pinned = takes_new_pin(true, true);
    let resolved = takes_new_pin(false, true);
    let other = takes_new_pin(true, false);
    assert(pinned && !resolved && !other); // checks title_history_pin_rule with title_history_client::only_a_matching_new_pin_is_taken_over in title_history::only_a_matching_new_pin_is_taken_over
}

fn only_owner_titles_follow_the_claim(owner: &str, agent: &str, title: &str, at: &str) {
    let span = TitleSpan { after: 3, through: 5, claimed: 7, current: 9 };
    let now = TitledAgent { agent, title: Some(title), updated_at: at };
    let last = LoggedTitle { seq: 5, agent, title: Some((title, owner)), appended_at: at };
    let shown = title_entry(true, span, now, owner, last);
    let hidden = title_entry(true, span, TitledAgent { title: None, ..now }, owner, last);
    let earlier = title_entry(true, span, TitledAgent { title: None, ..now }, owner, LoggedTitle { seq: 4, ..last });
    let other = title_entry(true, span, now, owner, LoggedTitle { title: None, ..last });
    let old = title_entry(true, span, now, owner, LoggedTitle { seq: 3, title: None, ..last });
    let forgiven = title_entry(false, span, now, owner, LoggedTitle { seq: 3, title: None, ..last });
    let after = title_entry(false, span, now, owner, last);
    assert(shown && !hidden && earlier && !other && old && !forgiven && !after); // checks title_history_entry_rule with title_history_client::only_owner_titles_follow_the_claim in title_history::only_owner_titles_follow_the_claim
}

fn pages_reach_the_end_of_the_log() {
    let next = next_page(3, 104, 100);
    let last = next_page(103, 104, 100);
    let edge = next_page(u64::MAX - 1, u64::MAX, 100);
    assert(next == Some(103u64) && last is None && edge is None); // checks title_history_page_rule with title_history_client::pages_reach_the_end_of_the_log in title_history::pages_reach_the_end_of_the_log
}

} // verus!
