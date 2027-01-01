//! Transport is supplied by the admitted bridge. Never retry an ambiguous resume.
use super::acp_evidence as rules;
use serde_json::Value;

// formal: blocked — Preserve the original response until the method decision. | Retained JSON owner and transport callbacks | Only retained_restore admits a load after resume. session_reply binds the result to the original session. | acp_evidence_tests::only_a_missing_method_may_issue_a_second_request
pub async fn restore<F: std::ops::Deref<Target = Value>, E>(
    session: &str,
    resume: bool,
    native: impl AsyncFnOnce() -> Result<F, E>,
    load: impl AsyncFnOnce() -> Result<F, E>,
    response: impl FnOnce(F) -> Result<F, E>,
    reject: impl FnOnce() -> E,
) -> Result<(), E> {
    let reply = if resume {
        let frame = native().await?;
        if rules::retained_restore(frame.pointer("/error/code").and_then(Value::as_i64)) {
            drop(frame);
            load().await?
        } else {
            response(frame)?
        }
    } else {
        load().await?
    };
    if !rules::session_reply(session, reply.get("sessionId").map(Value::as_str)) {
        return Err(reject());
    }
    Ok(())
}
