use crate::outbox_claim_metadata::claim_control_scalar;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn lifecycle_request_name_rule(name: &str, result: bool) -> bool {
    let scalars = name@;
    let control = exists|i: int| 0 <= i < scalars.len()
        && claim_control_scalar(#[trigger] scalars[i]);
    result <==> (
        0 < name.spec_bytes().len() <= 80 && 0 < scalars.len() <= 64
        && !scalars[0].is_whitespace() && !scalars.last().is_whitespace() && !control
    )
}

pub open spec fn lifecycle_request_message_rule(
    message: Option<&str>, bound: usize, result: bool,
) -> bool {
    match message {
        None => result,
        Some(text) => cma_sandbox_domain::first_message_shape::first_message_text_matches(text, bound, result),
    }
}

}
