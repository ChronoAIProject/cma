/// Deployment identity supplied by the startup configuration boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Development,
    Staging,
    Production,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvironmentContext {
    environment: Environment,
}

impl EnvironmentContext {
    /// Accept only exact markers. The context retains no raw configuration input.
    pub fn from_marker(marker: Option<&str>) -> Self {
        let environment = match marker {
            Some("development") => Environment::Development,
            Some("staging") => Environment::Staging,
            Some("production") => Environment::Production,
            _ => Environment::Unknown,
        };
        Self { environment }
    }

    pub fn environment(self) -> Environment {
        self.environment
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_exact_environment_markers() {
        for (marker, expected) in [
            (Some("development"), Environment::Development),
            (Some("staging"), Environment::Staging),
            (Some("production"), Environment::Production),
            (None, Environment::Unknown),
            (Some(""), Environment::Unknown),
            (Some("Staging"), Environment::Unknown),
            (Some(" staging"), Environment::Unknown),
            (Some("staging\n"), Environment::Unknown),
            (Some("other"), Environment::Unknown),
        ] {
            assert_eq!(
                EnvironmentContext::from_marker(marker).environment(),
                expected
            );
        }
    }
}
