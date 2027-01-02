//! Decisions for marshaling retained startup skill material to the runtime.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_skills_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupSkillMaterial<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupRuntimeSkill<'a> {
    pub id: &'a str,
    pub version: Option<&'a str>,
    pub digest: &'a str,
    pub locator: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupSkillStep<'a> {
    Done,
    Read(usize),
    Locator(&'a str),
    Refuse,
}

/// Rule — Keep pairwise positional equality and check the locator only for a
/// complete exact material pair. A different roster length fails before any read.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_skill_step_result(count, observed_count, index, pair, step),
))]
pub fn startup_skill_step<'a>(
    count: usize,
    observed_count: usize,
    index: usize,
    pair: Option<(StartupSkillMaterial<'_>, StartupRuntimeSkill<'a>)>,
) -> StartupSkillStep<'a> {
    use StartupSkillStep::*;
    if count != observed_count || index > count {
        return Refuse;
    }
    if index == count {
        return Done;
    }
    match pair {
        None => Read(index),
        Some((expected, observed))
            if expected.id == observed.id
                && matches!(observed.version, Some(version) if version == expected.version)
                && expected.digest == observed.digest =>
        {
            Locator(observed.locator)
        }
        Some(_) => Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupLocatorStep {
    Parse,
    Accept,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupParsedLocator<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

/// Rule — Parse only bounded locators. A parsed locator needs HTTPS, a host,
/// and no user, password, or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_locator_step_result(length, parsed, step),
))]
pub fn startup_locator_step(
    length: usize,
    parsed: Option<Option<StartupParsedLocator<'_>>>,
) -> StartupLocatorStep {
    use StartupLocatorStep::*;
    if length > 2048 {
        return Refuse;
    }
    match parsed {
        None => Parse,
        Some(Some(url))
            if url.scheme == "https"
                && url.host.is_some()
                && url.username.is_empty()
                && url.password.is_none()
                && url.fragment.is_none() =>
        {
            Accept
        }
        Some(_) => Refuse,
    }
}
