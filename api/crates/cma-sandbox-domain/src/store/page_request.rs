use super::SandboxStoreError;

pub const MAX_PAGE_SIZE: u16 = {
    assert!(cma_types::MAX_PAGE_SIZE <= u16::MAX as u32);
    cma_types::MAX_PAGE_SIZE as u16
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: u16,
    pub cursor: Option<String>,
}

impl PageRequest {
    pub fn new(limit: u16, cursor: Option<String>) -> Result<Self, SandboxStoreError> {
        // Sandbox stores retain the cursor for the owning endpoint to interpret.
        cma_types::PageRequest::new(u32::from(limit), None)
            .map_err(|_| SandboxStoreError::InvalidPage)?;
        Ok(Self { limit, cursor })
    }
}

impl Default for PageRequest {
    fn default() -> Self {
        Self {
            limit: MAX_PAGE_SIZE,
            cursor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}
