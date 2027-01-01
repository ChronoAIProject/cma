//! Routing information for the persisted owner observation.

/// The collection that stores the current Agent Manager ownership lease.
pub const OWNERS: &str = "cma_agent_manager_owners";

/// Mongo lookup fields for the ownership observation of each scanned command.
/// The caller applies this stage after limiting the command page.
pub const COMMAND_SCAN_OWNER_LOOKUP: [(&str, &str); 4] = [
    ("from", OWNERS),
    ("localField", "command.agent_id"),
    ("foreignField", "_id"),
    ("as", "scan_owner"),
];
