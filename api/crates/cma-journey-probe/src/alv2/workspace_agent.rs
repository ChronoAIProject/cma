//! Workspace, Agent creation, Turn and Agent control qualification.

mod assessment;
mod authority;
mod catalog;
mod predicates;
mod replay;
mod row_checks;

use super::{
    evidence::{Error, Result},
    types::{CaseClass, CaseContext, OperationResult, PlanCase, SubjectRole},
};

pub(crate) use assessment::assess_manifest;
#[cfg(test)]
pub(crate) use assessment::{assess, assess_population};
pub(crate) use catalog::cases;
pub(crate) use predicates::Rejection;
pub(crate) use replay::assess_replays;
#[cfg(test)]
pub(crate) use tests::authority_cases::agent_gateway::{
    agent_authority_fixture, AuthorityMutation,
};

/// Import a single independently observed case under its frozen manifest identity.
pub(crate) async fn run(case: &PlanCase, context: &CaseContext<'_>) -> Result<OperationResult> {
    if case != context.case || !context.manifest.cases.contains(case) {
        return Err(Error::Invalid("workspace or Agent case selection"));
    }
    let spec = cases()
        .into_iter()
        .find(|entry| {
            entry.row == case.row_id
                && entry.variant == case.variant.as_str()
                && entry.class == case.class
        })
        .ok_or(Error::Invalid("workspace or Agent case variant"))?;
    if !spec
        .expected_fault_kinds
        .iter()
        .all(|kind| case.expected_fault_kinds.contains(kind))
    {
        return Err(Error::Invalid("workspace or Agent planned fault coverage"));
    }
    let fixture = context
        .manifest
        .fixtures
        .iter()
        .find(|fixture| fixture.fixture_id == case.fixture_id)
        .ok_or(Error::Invalid("workspace or Agent fixture"))?;
    let result = context.observe()?;
    if result.sample.subjects.iter().any(|subject| {
        subject.role != SubjectRole::Control && subject.owner_ref != fixture.owner_ref
    }) {
        return Err(Error::Invalid("workspace or Agent fixture owner"));
    }
    if case.class == CaseClass::Realism && !authority::live_fixture(fixture, &result) {
        return Err(Error::Invalid("workspace or Agent realism fixture"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
