use super::Supervisor;
use crate::failure::Result;

impl Supervisor {
    pub(crate) fn removal_writer_guard(&self) -> Result<Option<std::fs::File>> {
        if self.config.home_identity.is_none() {
            return Ok(None);
        }
        crate::workspace_removal_writer::guard(&self.config, &self.boot_id).map(Some)
    }
}
