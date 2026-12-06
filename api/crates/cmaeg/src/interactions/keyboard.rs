//! Platform controls derived from an interaction card's message.
use super::card::{Card, Error};
use serde_json::Value;

pub(super) use cmaeg_execution::delivery::interactions::controls::actions;
pub use cmaeg_execution::delivery::interactions::controls::has_controls;

pub(super) fn keyboard(card: &Card) -> Result<Value, Error> {
    cmaeg_execution::delivery::interactions::controls::keyboard(&card.message, &card.id)
}
