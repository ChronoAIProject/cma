use cma_sandbox_adapter::permanent_custody::body_policy::{
    custody_body_chunk_allowed, custody_body_declaration_allowed,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_body_declaration(declared: Option<u64>, limit: u64) {
    let allowed = custody_body_declaration_allowed(declared, limit);
    let ghost fits = match declared {
        None => true,
        Some(bytes) => bytes < limit || bytes == limit,
    };
    assert(allowed == fits); // checks custody_body_declaration_rule with check_custody_body_declaration in permanent_custody::custody_body_limits_preserve_the_declared_and_streamed_edges
    let unreported = custody_body_declaration_allowed(None, 0);
    let exact = custody_body_declaration_allowed(Some(16), 16);
    let excess = custody_body_declaration_allowed(Some(17), 16);
    assert(unreported && exact && !excess);
}

pub fn check_custody_body_chunk(retained: usize, incoming: usize, limit: usize) {
    let allowed = custody_body_chunk_allowed(retained, incoming, limit);
    let ghost overflow = retained > limit || incoming as int > limit as int - retained as int;
    assert(!allowed == (limit < usize::MAX && overflow)); // checks custody_body_chunk_rule with check_custody_body_chunk in permanent_custody::custody_body_limits_preserve_the_declared_and_streamed_edges
    let edge = custody_body_chunk_allowed(15, 1, 16);
    let excess = custody_body_chunk_allowed(16, 1, 16);
    let full = custody_body_chunk_allowed(usize::MAX, 1, usize::MAX);
    assert(edge && !excess && full);
}

}
