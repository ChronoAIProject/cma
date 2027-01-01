#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_text_spec.rs");

// Rule — A retained model is optional. Its original text fits 256 UTF-8 bytes, with no edge whitespace or Unicode control scalar.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_model_rule(model, valid)))]
pub fn valid_retained_model(model: Option<&str>) -> bool {
    match model {
        None => true,
        Some(model) => {
            if model.as_bytes().len() > 256 {
                return false;
            }
            let mut scalars = model.chars();
            if let Some(first) = scalars.next() {
                if first.is_whitespace() || scalars.next_back().unwrap_or(first).is_whitespace() {
                    return false;
                }
            }
            !model.chars().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(control: bool =>
                    ensures control == retained_model_control(scalar),
                ))]
                |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
            )
        }
    }
}

// Rule — A retained native conversation ID has a non-whitespace scalar and fits 512 UTF-8 bytes.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_native_id_rule(id, valid)))]
pub fn valid_retained_native_id(id: &str) -> bool {
    id.as_bytes().len() <= 512
        && id.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool =>
                ensures nonblank == !scalar.is_whitespace(),
            ))]
            |scalar: char| !scalar.is_whitespace(),
        )
}
