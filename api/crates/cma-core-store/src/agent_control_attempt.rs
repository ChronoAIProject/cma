//! The types and decisions of one Agent control transaction. The runner that holds the session stays with its caller.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Timestamp, error::Error};

pub mod rules;
pub use rules::{Body, Stage};

pub type Completion<T, W> = rules::Completion<T, W, Error, Timestamp>;
pub type Attempt<T, W> = rules::Attempt<T, W, SandboxStoreError, Error, Timestamp>;
pub type BodyError = rules::BodyError<SandboxStoreError, Error>;
