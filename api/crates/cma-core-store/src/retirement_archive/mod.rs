//! Persisted retirement archive formats and census queries.
pub mod activity;
#[doc(hidden)]
pub mod activity_rules;
pub mod budget;
#[doc(hidden)]
pub mod budget_rules;
pub mod catalog;
#[doc(hidden)]
pub mod catalog_rules;
mod census;
#[doc(hidden)]
pub mod census_rules;
pub mod evidence;
#[doc(hidden)]
pub mod evidence_rules;
pub mod export;
#[doc(hidden)]
pub mod export_rules;
pub mod legacy_census;
pub mod lineage;
#[doc(hidden)]
pub mod lineage_rules;
mod model;
#[doc(hidden)]
pub mod model_rules;
pub mod original;
#[doc(hidden)]
pub mod original_rules;
pub mod pre_backup_account_census;
pub mod pre_backup_census;
pub mod pre_resource_execution_census;
pub mod pre_usage_capture_account_census;
pub mod pre_usage_capture_backup_census;
pub mod pre_usage_capture_census;
pub mod release;
#[doc(hidden)]
pub mod release_rules;
pub mod removal;
#[doc(hidden)]
pub mod removal_rules;
pub mod selection;
#[doc(hidden)]
pub mod selection_rules;
pub use census::{compatible_historical_record, validate_census};
pub use model::*;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const REFUSED: &str =
    "retirement archive command refused or incomplete; reconcile the original operation";
