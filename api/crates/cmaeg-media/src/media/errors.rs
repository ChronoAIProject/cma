use std::fmt;

/// Why an attachment's bytes could not be produced.
///
/// The variants carry no data on purpose: whatever reaches a log line, a span
/// or a client is one of these fixed codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// No locator, or a locator this activity and channel cannot resolve.
    NotRetrievable,
    TooLarge,
    Unauthorized,
    NotFound,
    TimedOut,
    /// Any 5xx other than 503, or a transport failure.
    Upstream,
    /// Refused by policy or by the upstream for a reason other than the above.
    Rejected,
    /// The upstream answered 503: a transient overload worth retrying later.
    Busy,
    RateLimited,
}

impl FetchError {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotRetrievable => "not_retrievable",
            Self::TooLarge => "too_large",
            Self::Unauthorized => "unauthorized",
            Self::NotFound => "not_found",
            Self::TimedOut => "timed_out",
            Self::Upstream => "upstream",
            Self::Rejected => "rejected",
            Self::Busy => "busy",
            Self::RateLimited => "rate_limited",
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::error::Error for FetchError {}
