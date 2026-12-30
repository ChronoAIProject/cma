//! Persisted retirement archive formats and census queries.
pub mod activity;
pub mod budget;
mod census;
pub mod evidence;
mod model;
pub use census::{compatible_historical_record, validate_census};
pub use model::*;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const REFUSED: &str =
    "retirement archive command refused or incomplete; reconcile the original operation";
