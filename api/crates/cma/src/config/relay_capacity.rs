#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RelayCapacityConfig {
    pub ordinary_limit: u16,
    pub control_limit: usize,
    pub observer_limit: usize,
}

impl Default for RelayCapacityConfig {
    fn default() -> Self {
        Self {
            ordinary_limit: layer2_core::platform::DEFAULT_ORDINARY_RELAY_REQUESTS,
            control_limit: 84,
            observer_limit: 384,
        }
    }
}

impl RelayCapacityConfig {
    pub(super) fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        let defaults = Self::default();
        Ok(Self {
            ordinary_limit: super::runtime_capacity::number(
                lookup,
                "CHRONO_AGENT_MANAGER_RELAY_STREAM_LIMIT",
                usize::from(defaults.ordinary_limit),
                1,
                usize::from(layer2_core::platform::MAX_ORDINARY_RELAY_REQUESTS),
            )? as u16,
            ..defaults
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bounded_ordinary_pool_is_configurable() {
        let parse = |limit: &str| RelayCapacityConfig::from_lookup(&mut |_| Ok(Some(limit.into())));
        assert_eq!(
            RelayCapacityConfig::from_lookup(&mut |_| Ok(None)).unwrap(),
            RelayCapacityConfig {
                ordinary_limit: 256,
                control_limit: 84,
                observer_limit: 384,
            }
        );
        assert_eq!(
            parse("384").unwrap(),
            RelayCapacityConfig {
                ordinary_limit: 384,
                ..RelayCapacityConfig::default()
            }
        );
        for limit in ["0", "4097", " 256", "-1", "+1"] {
            assert!(parse(limit).is_err());
        }
    }
}
