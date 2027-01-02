use cma_operation_runner::fenced_timeout::start_agent_skills::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_skill_step(
    count: usize, received: usize, index: usize,
    pair: Option<(StartupSkillMaterial<'_>, StartupRuntimeSkill<'_>)>,
) {
    let decision = startup_skill_step(count, received, index, pair);
    let ghost same = pair matches Some((reference, actual))
        && reference.id@ == actual.id@ && reference.digest@ == actual.digest@
        && (actual.version matches Some(version) && reference.version@ == version@);
    let ghost in_range = count == received && index < received;
    assert((decision is Read) == (in_range && pair is None)); // checks startup_skill_step_result with start_agent_skills_client::check_startup_skill_step in start_agent_skills::startup_skills_retain_all_positions_and_fields_before_accepting_the_locator
    assert((decision is Done) == (count == received && index == count));
    assert((decision is Locator) == (same && in_range));
    assert(decision matches StartupSkillStep::Locator(locator) ==> locator == pair->Some_0.1.locator);
    assert(decision matches StartupSkillStep::Read(next) ==> next == index);
}

pub fn check_startup_locator_step(length: usize, parsed: Option<Option<StartupParsedLocator<'_>>>) {
    let decision = startup_locator_step(length, parsed);
    let ghost allowed = parsed matches Some(Some(url)) && url.scheme@ == "https"@
        && url.host is Some && url.username@.len() == 0 && url.password is None && url.fragment is None;
    assert((decision is Accept) == (length <= 2048 && allowed)); // checks startup_locator_step_result with start_agent_skills_client::check_startup_locator_step in start_agent_skills::startup_skill_locator_bounds_the_original_url_and_rejects_credentials_and_fragments
    assert((decision is Parse) == (length <= 2048 && parsed is None));
    assert((decision is Refuse) == (length > 2048 || (parsed is Some && !allowed)));
}

}
