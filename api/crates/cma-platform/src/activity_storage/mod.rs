//! Activity pagination bounds and stored page item contract.

mod bounds;
mod page_item;

pub use bounds::{recorded_range_bound, recorded_range_start};
pub use page_item::ActivityPageItem;
