//! Typed capture of resolved startup settings and their safe wire representation.
#![forbid(unsafe_code)]
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod canonical;
mod descriptor;
mod descriptor_validity;
mod lookup;
mod observation;
mod observation_rules;
mod projection_rules;
mod redaction;
mod registry_rows;
mod snapshot;
mod snapshot_rules;
#[cfg(test)]
mod tests;
mod wire_variants;

#[cfg(verus_keep_ghost)]
include!("canonical_spec.rs");
#[cfg(verus_keep_ghost)]
include!("descriptor_validity_spec.rs");
#[cfg(verus_keep_ghost)]
include!("observation_rules_spec.rs");
#[cfg(verus_keep_ghost)]
include!("projection_rules_spec.rs");
#[cfg(verus_keep_ghost)]
include!("snapshot_rules_spec.rs");
#[cfg(verus_keep_ghost)]
include!("snapshot_spec.rs");
#[cfg(verus_keep_ghost)]
include!("wire_variants_spec.rs");

pub use descriptor::{
    Bundle, Descriptor, HttpOrigin, HttpOriginList, Labels, Mode, Protected, ReadPhase, Registry,
    Scope, SecretSlot, Service, Setting,
};

/// Declare typed handles and their registry entries in one place.
#[macro_export]
macro_rules! settings {
    ($table:ident { $($visibility:vis $name:ident: $type:ty = $declaration:expr;)* }) => {
        $($visibility static $name: $crate::Setting<$type> = $declaration;)*
        pub(crate) static $table: &[&$crate::Descriptor] = &[$($name.descriptor()),*];
    };
}
pub use lookup::{ProcessEnv, RegisteredLookup};
pub use observation::{BundleId, Origin, Reason, Recorder, State};
pub use redaction::PublicProjection;
pub use snapshot::{
    EncodeError, SanitizedSnapshot, SnapshotReader, StartupMetadata, StartupSnapshotCell,
    MAX_SNAPSHOT_BYTES,
};
