//! Owner selection and notices displayed by the console.

/// Whose channels the session looks at: a selection, never a grant.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OwnerSelection {
    Personal,
    Organization(String),
}

/// A one-time notice shown on the next page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Flash {
    AdminEnded { organization: String },
    OwnerRefused,
}

/// An organization offered by the owner switcher; display only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgChoice {
    pub id: String,
    pub name: String,
    pub admin: bool,
}
