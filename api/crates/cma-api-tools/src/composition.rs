//! Tool and discovery routers using the Agent Manager's REST problem policy.

pub mod a2a;
pub mod mcp;

use crate::ProblemRenderer;

const TOOL_PROBLEMS: ProblemRenderer = ProblemRenderer {
    document: cma_api_rest::rest::problem_document,
    response: cma_api_rest::rest::problem_response,
};
