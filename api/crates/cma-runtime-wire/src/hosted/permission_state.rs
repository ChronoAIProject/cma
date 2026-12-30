pub const MAX_OPTIONS: usize = 64;
pub const MAX_OPTION_BYTES: usize = 256;

use crate::{AdapterError, Result};
use agent_client_protocol_schema::v1::PermissionOption;

pub fn validate(options: &[PermissionOption]) -> Result<()> {
    if options.len() > MAX_OPTIONS
        || options
            .iter()
            .any(|option| option.option_id.0.len() > MAX_OPTION_BYTES)
    {
        return Err(invalid());
    }
    Ok(())
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("runtime permission retention shape exceeds its bounds".into())
}
