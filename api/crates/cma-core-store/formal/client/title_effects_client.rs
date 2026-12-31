use cma_core_store::agent_title_state::mutation::rules::{Effect, Source};
use cma_core_store::agent_titles::effects::rules::*;
use cma_core_store::agent_titles::rules::TitleFailure;
use vstd::prelude::*;

verus! {

fn check_title_shown_ready(effect: Effect<'_>) {
    let ready = title_shown_ready(Effect::Legacy, true);
    let unresolved = title_shown_ready(Effect::Unresolved, true);
    assert(ready && !unresolved); // checks title_shown_ready_rule with check_title_shown_ready in title_effects::custody_shows_an_empty_effect_as_ready
    let off = title_shown_ready(effect, false);
    assert(!off);
}

fn check_title_begin(answered: bool) {
    let first = title_begin(RetainedRequest::Ready);
    let again = title_begin(RetainedRequest::Retained { same: true, answered: false });
    let settled = title_begin(RetainedRequest::Retained { same: true, answered: true });
    assert(first is Write && again is Confirm && settled is Refuse); // checks title_begin_rule with check_title_begin in title_effects::only_a_ready_agent_retains_a_request
    let foreign = title_begin(RetainedRequest::Retained { same: false, answered });
    let unknown = title_begin(RetainedRequest::Unknown);
    assert(foreign is Refuse && unknown is Refuse);
}

fn check_title_request_open(request: RetainedRequest) {
    let open = title_request_open(RetainedRequest::Retained { same: true, answered: false }, true);
    let answered = title_request_open(RetainedRequest::Retained { same: true, answered: true }, true);
    assert(open && !answered); // checks title_request_open_rule with check_title_request_open in title_effects::only_the_open_request_of_the_claim_is_sent
    let foreign = title_request_open(request, false);
    assert(!foreign);
}

fn check_title_accept(same_answer: bool, answered: bool) {
    let first = title_accept(RetainedRequest::Retained { same: true, answered: false }, same_answer);
    let repeated = title_accept(RetainedRequest::Retained { same: true, answered: true }, same_answer);
    assert(first is Write && repeated == TitleAccept::Settled(same_answer)); // checks title_accept_rule with check_title_accept in title_effects::the_first_answer_stays
    let foreign = title_accept(RetainedRequest::Retained { same: false, answered }, same_answer);
    assert(foreign == TitleAccept::Settled(false));
}

fn check_title_claim_live(stored: Option<Source>) {
    let fallback = title_claim_live(ClaimedAgent { same_agent: true, deleted: false, stored: Some(Source::Fallback), leased: true });
    let generated = title_claim_live(ClaimedAgent { same_agent: true, deleted: false, stored: Some(Source::Generated), leased: true });
    assert(fallback && !generated); // checks title_claim_live_rule with check_title_claim_live in title_effects::a_live_claim_matches_the_unchanged_agent
    let deleted = title_claim_live(ClaimedAgent { same_agent: true, deleted: true, stored, leased: true });
    let released = title_claim_live(ClaimedAgent { same_agent: true, deleted: false, stored, leased: false });
    assert(!deleted && !released);
}

fn check_title_effect_row() {
    let found = title_effect_row(Some(7u8));
    let missing = title_effect_row::<u8>(None);
    assert((found matches Ok(value) && value == 7) && (missing matches Err(failure) && failure is NotFound)); // checks title_effect_row_rule with check_title_effect_row in title_effects::a_missing_row_is_not_found
}

}
