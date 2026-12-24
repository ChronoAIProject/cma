//! Definitions that move to `cma-core-store`.

/// How the admission learned that its prepared hit committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PreparedCommit {
    /// The admission transaction's own commit was acknowledged.
    Confirmed,
    /// An unacknowledged commit was positively reconciled as this creation.
    Reconciled,
}

impl PreparedCommit {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Reconciled => "reconciled",
        }
    }
}
