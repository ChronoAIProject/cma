//! Browser observations and control on the same Agent file authority.

use layer2_core::sandbox::agent_filesystem::{AgentFileService, BrowserFileEffects};

pub struct AgentBrowserService<'a> {
    pub(crate) effects: BrowserFileEffects<'a>,
}

impl<'a> AgentBrowserService<'a> {
    // formal: no decision — Borrow the existing Agent file effect port.
    pub fn new(files: &'a AgentFileService) -> Self {
        Self {
            effects: files.browser_effects(),
        }
    }
}
