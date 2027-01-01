use cma_access::*;
use vstd::prelude::*;

include!("checks.rs");

#[path = "inventory_client.rs"]
mod inventory_client;

#[path = "revocation_status_client.rs"]
mod revocation_status_client;

#[path = "startup_credential_client.rs"]
mod startup_credential_client;

mod observed_share_client;


#[path = "agent_tool_admission_client.rs"]
mod agent_tool_admission_client;
