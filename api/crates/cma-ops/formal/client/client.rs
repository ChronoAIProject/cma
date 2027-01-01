include!("task_client.rs");

#[path = "p_rows.rs"]
mod p_rows;

#[path = "ledger_collection.rs"]
mod ledger_collection;

#[path = "ledger_reads.rs"]
mod ledger_reads;

#[path = "segment_operator_authority_client.rs"]
mod segment_operator_authority_client;

#[path = "segment_operator_parse_client.rs"]
mod segment_operator_parse_client;

#[path = "segment_operator_execution_client.rs"]
mod segment_operator_execution_client;

#[path = "expiry_supervision_client.rs"]
mod expiry_supervision_client;

#[path = "ledger_collection_snapshot_client.rs"]
mod ledger_collection_snapshot_client;

#[path = "archive_readback_client.rs"]
mod archive_readback_client;

#[path = "archive_command_client.rs"]
mod archive_command_client;

#[path = "measured_capture_client.rs"]
mod measured_capture_client;

#[path = "catalog_export_command_client.rs"]
mod catalog_export_command_client;

#[path = "catalog_projection_client.rs"]
mod catalog_projection_client;

#[path = "catalog_snapshot_client.rs"]
mod catalog_snapshot_client;

#[path = "catalog_snapshot_wire_client.rs"]
mod catalog_snapshot_wire_client;

#[path = "ledger_retirement_client.rs"]
mod ledger_retirement_client;
