//! Defaults apply only before the first durable platform settings document exists.
use crate::PlatformSettings;

#[derive(Debug, Clone, Copy, Default)]
pub struct InitialSettings {
    visitor_two_sandboxes: bool,
}

impl InitialSettings {
    // formal: no decision — Store the supplied visitor allowance flag.
    pub fn new(visitor_two_sandboxes: bool) -> Self {
        Self {
            visitor_two_sandboxes,
        }
    }

    pub fn platform(self) -> PlatformSettings {
        let mut settings = PlatformSettings::default();
        settings.limits.visitor_max_sandboxes = crate::rules::initial_visitor_cap(
            self.visitor_two_sandboxes,
            settings.limits.visitor_max_sandboxes,
        );
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_changes_only_the_initial_visitor_sandbox_allowance() {
        let off = InitialSettings::default().platform();
        assert_eq!(off.limits.visitor_max_sandboxes, 1);
        assert_eq!(off, InitialSettings::new(false).platform());
        let mut on = InitialSettings::new(true).platform();
        assert_eq!(on.limits.visitor_max_sandboxes, 2);
        assert_eq!(on.limits.visitor_max_launches_per_day, 5);
        assert!(!on.model_budget.enabled);
        on.limits.visitor_max_sandboxes = 1;
        assert_eq!(on, off);
    }
}
