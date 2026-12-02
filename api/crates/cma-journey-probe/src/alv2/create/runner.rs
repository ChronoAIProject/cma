use super::{validate_creation, CreationVariant};
use crate::alv2::{
    evidence::{Error, Result},
    types::{CaseClass, CaseContext, ModelMode, OperationResult, PlanCase, Verdict, WarmKind},
};

/// Bind an actual creation observation to the immutable predeclared case before
/// writing its original attempts and independent authority records.
pub(super) fn complete_case(
    case: &PlanCase,
    context: &CaseContext<'_>,
    mut observed: OperationResult,
) -> Result<OperationResult> {
    let variant = CreationVariant::parse(case.variant.as_str())
        .ok_or(Error::Invalid("unknown creation variant"))?;
    let sample = &observed.sample;
    if case != context.case
        || !context.manifest.cases.iter().any(|planned| planned == case)
        || case.row_id != variant.row()
        || sample.row != case.row_id
        || sample.case_id != case.case_id
        || sample.fixture_id != case.fixture_id
        || sample.variant != case.variant
        || sample.population != case.population
        || sample.class != case.class
        || sample.run_id != context.manifest.run_id
        || &sample.manifest_sha256 != context.evidence.manifest_sha256()
    {
        return Err(Error::Invalid("creation case evidence identity"));
    }
    let fixture = context
        .manifest
        .fixtures
        .iter()
        .find(|fixture| fixture.fixture_id == case.fixture_id)
        .ok_or(Error::Invalid("missing creation fixture"))?;
    let warm_kind = if variant.desktop() {
        WarmKind::Desktop
    } else if variant.warm() {
        WarmKind::Standard
    } else {
        WarmKind::None
    };
    if fixture.warm_kind != warm_kind
        || (case.class == CaseClass::Realism && fixture.model_mode != ModelMode::Live)
        || sample
            .subjects
            .iter()
            .any(|subject| subject.owner_ref != fixture.owner_ref)
    {
        return Err(Error::Invalid("creation fixture scope or cohort"));
    }

    let checks = validate_creation(&observed, &context.manifest.clocks);
    observed.sample.ok =
        !checks.is_empty() && checks.iter().all(|check| check.verdict == Verdict::Pass);
    if !observed.sample.ok {
        observed.sample.reason_code =
            crate::alv2::types::Id::new("creation_checks_pending").expect("static reason");
    }
    Ok(observed)
}
