use cma_sandbox_domain::agent_title::{
    sanitize_agent_title, sanitized_title, validate_agent_title, AGENT_TITLE_SCALARS, TitleRejection,
};
use cma_sandbox_domain::agent_title::{
    agent_title_rejection, sanitized_title_text, title_has_control,
};
use vstd::prelude::*;

verus! {

fn check_title_cleanup(raw: &str, expected: &str, limit: usize)
    requires sanitized_title_text(raw@, limit) == Some(expected@),
{
    let title = sanitized_title(raw, limit);
    let ghost unchanged = (&title) matches Some(title) && title@ == expected@;
    assert(unchanged); // checks sanitized_title_result with agent_title_client::check_title_cleanup in agent_title_cases::title_cleanup_preserves_the_original_scalar_order
}

fn check_title_validation(
    canonical: &str, long_with_control: &str, control: &str, decorated: &str,
)
    requires
        sanitized_title_text(canonical@, AGENT_TITLE_SCALARS) == Some(canonical@),
        0 < canonical@.len() <= AGENT_TITLE_SCALARS,
        !title_has_control(canonical@),
        long_with_control@.len() > AGENT_TITLE_SCALARS,
        title_has_control(long_with_control@),
        0 < control@.len() <= AGENT_TITLE_SCALARS,
        title_has_control(control@),
        0 < decorated@.len() <= AGENT_TITLE_SCALARS,
        !title_has_control(decorated@),
        sanitized_title_text(decorated@, AGENT_TITLE_SCALARS) != Some(decorated@),
{
    proof { reveal_strlit(""); }
    let empty = validate_agent_title("");
    let long = validate_agent_title(long_with_control);
    let control = validate_agent_title(control);
    let decorated = validate_agent_title(decorated);
    let valid = validate_agent_title(canonical);
    let ghost exact = empty == Err(TitleRejection::Empty)
        && long == Err(TitleRejection::TooLong)
        && control == Err(TitleRejection::ContainsControl)
        && decorated == Err(TitleRejection::NotSanitized)
        && valid == Ok(());
    assert(exact); // checks validate_agent_title_result with agent_title_client::check_title_validation in agent_title_cases::title_validation_preserves_refusal_order_and_fixed_point
}

fn check_title_sanitizing(raw: &str, canonical: &str, rejected: &str)
    requires sanitized_title_text(raw@, AGENT_TITLE_SCALARS) == Some(canonical@),
        agent_title_rejection(canonical@) is None,
        sanitized_title_text(rejected@, AGENT_TITLE_SCALARS) is None,
{
    let title = sanitize_agent_title(raw);
    let refused = sanitize_agent_title(rejected);
    let ghost exact = ((&title) matches Some(cleaned) && cleaned@ == canonical@) && refused is None;
    assert(exact); // checks sanitize_agent_title_result with agent_title_client::check_title_sanitizing in agent_title_cases::sanitizing_returns_only_the_exact_validated_title
}

}
