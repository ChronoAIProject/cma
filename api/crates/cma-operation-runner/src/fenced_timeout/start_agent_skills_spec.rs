verus! {

pub open spec fn startup_skill_step_result(
    count: usize, observed_count: usize, index: usize,
    pair: Option<(StartupSkillMaterial<'_>, StartupRuntimeSkill<'_>)>, step: StartupSkillStep<'_>,
) -> bool {
    let equal = count == observed_count;
    let within = equal && index < count;
    let exact = pair matches Some((expected, observed))
        && (expected.id@, expected.digest@) == (observed.id@, observed.digest@)
        && (observed.version matches Some(version) && version@ == expected.version@);
    &&& (step is Done <==> equal && index == count)
    &&& (step is Read <==> within && pair is None)
    &&& (step matches StartupSkillStep::Read(selected) ==> selected == index)
    &&& (step is Locator <==> within && exact)
    &&& (step matches StartupSkillStep::Locator(locator) ==> locator == pair->Some_0.1.locator)
    &&& (step is Refuse <==> !equal || index > count || (within && pair is Some && !exact))
}

pub open spec fn startup_locator_step_result(
    length: usize, parsed: Option<Option<StartupParsedLocator<'_>>>, step: StartupLocatorStep,
) -> bool {
    let allowed = parsed matches Some(Some(url)) && url.scheme@ == "https"@
        && url.host is Some && url.username@.len() == 0 && url.password is None && url.fragment is None;
    &&& (step is Parse <==> length <= 2048 && parsed is None)
    &&& (step is Accept <==> length <= 2048 && allowed)
    &&& (step is Refuse <==> length > 2048 || (parsed is Some && !allowed))
}

}
