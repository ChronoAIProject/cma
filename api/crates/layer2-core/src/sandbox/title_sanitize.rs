// formal: no decision — Pass the original title text and scalar limit to cma_sandbox_domain::agent_title::sanitized_title.
pub(super) fn sanitized_title(value: &str, limit: usize) -> Option<String> {
    cma_sandbox_domain::agent_title::sanitized_title(value, limit)
}
