pub mod compile;
mod definitions;
pub mod unique_json;
pub mod values;
pub use definitions::{hash, Error, JSON_VERSION, MAX_JSON_BYTES, MAX_SUBMITTED_BYTES, SCREEN};

#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tests;
