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

/// An entry of the claim, or an owner title of this Agent; the last one is the title and the time of the Agent. Written without the rule.
spec fn owner_title(span: TitleSpan, now: TitledAgent<'_>, owner: &str, entry: LoggedTitle<'_>) -> bool {
    entry.seq <= span.after || (entry.agent@ == now.agent@ && (entry.title matches Some((title, source)) && source@ == owner@
        && (entry.seq < span.through || (now.title matches Some(shown) && shown@ == title@ && now.updated_at@ == entry.appended_at@))))
}

/// What the rule accepts for this entry alone.
spec fn accepted(span: TitleSpan, now: TitledAgent<'_>, owner: &str, entry: LoggedTitle<'_>) -> bool {
    title_history_entry_rule(true, span, now, owner, entry, true)
}

/// Every entry of one page or of one whole scan, as both readers hand them over. The answer goes on from the entries before it.
fn read_on(before: bool, span: TitleSpan, now: TitledAgent<'_>, owner: &str, page: &[LoggedTitle<'_>]) -> (read: bool)
    ensures read == (before && forall |at: int| 0 <= at < page@.len() ==> accepted(span, now, owner, #[trigger] page@[at])),
{
    let mut read = before;
    let mut at = 0;
    while at < page.len()
        invariant
            at <= page@.len(),
            read == (before && forall |i: int| 0 <= i < at ==> accepted(span, now, owner, #[trigger] page@[i])),
        decreases page@.len() - at,
    {
        read = title_entry(read, span, now, owner, page[at]);
        at += 1;
    }
    read
}

fn only_owner_titles_follow_the_claim(owner: &str, agent: &str, title: &str, at: &str, any: TitleSpan, seen: TitledAgent<'_>, first: &[LoggedTitle<'_>], second: &[LoggedTitle<'_>]) {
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
    // One bad and one good title, in both orders, with the end of a page between them.
    let (bad, good) = ([LoggedTitle { seq: 4, title: None, ..last }], [last]);
    let (good_first, bad_last) = ([LoggedTitle { seq: 4, ..last }], [LoggedTitle { title: None, ..last }]);
    let erased = read_on(read_on(true, span, now, owner, &bad), span, now, owner, &good);
    let ignored = read_on(read_on(true, span, now, owner, &good_first), span, now, owner, &bad_last);
    let both = read_on(read_on(true, span, now, owner, &good_first), span, now, owner, &good);
    // Any history in two pages: every entry counts, wherever it stands.
    let whole = read_on(read_on(true, any, seen, owner, first), any, seen, owner, second);
    proof { assert(bad@[0].title is None && bad_last@[0].title is None && good@[0] == last && good_first@[0].seq == 4); }
    assert(shown && !hidden && earlier && !other && old && !forgiven && !after && !erased && !ignored && both && whole == ((forall |i: int| 0 <= i < first@.len() ==> owner_title(any, seen, owner, #[trigger] first@[i])) && (forall |i: int| 0 <= i < second@.len() ==> owner_title(any, seen, owner, #[trigger] second@[i])))); // checks title_history_entry_rule with title_history_client::only_owner_titles_follow_the_claim in title_history::only_owner_titles_follow_the_claim
}

fn pages_reach_the_end_of_the_log() {
    let next = next_page(3, 104, 100);
    let last = next_page(103, 104, 100);
    let edge = next_page(u64::MAX - 1, u64::MAX, 100);
    assert(next == Some(103u64) && last is None && edge is None); // checks title_history_page_rule with title_history_client::pages_reach_the_end_of_the_log in title_history::pages_reach_the_end_of_the_log
}

} // verus!
