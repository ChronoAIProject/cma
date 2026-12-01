use super::GatewayError;
use std::time::Duration;

pub(super) const MAX_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ResolutionRetryPolicy {
    #[default]
    Fixed,
    BoundedAuthority,
}

impl ResolutionRetryPolicy {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::BoundedAuthority => "bounded_authority",
        }
    }
}

pub(super) struct ResolutionRetry {
    policy: ResolutionRetryPolicy,
    poll: Duration,
    authority_streak: u8,
}

impl ResolutionRetry {
    pub(super) fn new(policy: ResolutionRetryPolicy, poll: Duration) -> Self {
        Self {
            policy,
            poll,
            authority_streak: 0,
        }
    }

    pub(super) fn reset(&mut self) {
        self.authority_streak = 0;
    }

    pub(super) fn refused(
        &mut self,
        error: GatewayError,
        jitter: impl FnOnce() -> u64,
    ) -> Duration {
        if self.policy == ResolutionRetryPolicy::Fixed || error != GatewayError::Authority {
            self.reset();
            return self.poll;
        }
        // Authority can denote a standby replica. Bound how long it waits
        // before it checks assignment again, even after sustained refusals.
        let floor_ms = 1_000u64 << self.authority_streak;
        self.authority_streak = (self.authority_streak + 1).min(2);
        Duration::from_millis(floor_ms + jitter() % (floor_ms / 4 + 1)).min(MAX_DELAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_authority_backoff_has_bounded_positive_jitter() {
        for sample in [0, 1, 250, 500, 1000, u64::MAX] {
            let mut retry = ResolutionRetry::new(
                ResolutionRetryPolicy::BoundedAuthority,
                Duration::from_secs(1),
            );
            for floor in [1000, 2000, 4000]
                .into_iter()
                .chain(std::iter::repeat_n(4000, 300))
            {
                let delay = retry.refused(GatewayError::Authority, || sample);
                assert_eq!(
                    delay,
                    Duration::from_millis(floor + sample % (floor / 4 + 1))
                );
                assert!(delay <= MAX_DELAY);
            }
        }
        let mut retry = ResolutionRetry::new(ResolutionRetryPolicy::Fixed, Duration::from_secs(10));
        assert_eq!(
            retry.refused(GatewayError::Authority, || panic!(
                "fixed retry must not sample jitter"
            )),
            Duration::from_secs(10)
        );
    }

    #[test]
    fn other_resolution_errors_do_not_inherit_authority_backoff() {
        let poll = Duration::from_secs(1);
        let mut retry = ResolutionRetry::new(ResolutionRetryPolicy::BoundedAuthority, poll);
        for error in [
            GatewayError::Unavailable,
            GatewayError::Protocol,
            GatewayError::InvalidConfiguration,
            GatewayError::Authentication,
            GatewayError::MissingMessageContentIntent,
            GatewayError::SessionLimitUnavailable,
            GatewayError::RateLimited,
        ] {
            assert_eq!(retry.refused(GatewayError::Authority, || 0), poll);
            assert_eq!(retry.refused(GatewayError::Authority, || 0), poll * 2);
            assert_eq!(
                retry.refused(error, || panic!("non-authority must not sample jitter")),
                poll
            );
        }
        assert_eq!(retry.refused(GatewayError::Authority, || 0), poll);
    }
}
