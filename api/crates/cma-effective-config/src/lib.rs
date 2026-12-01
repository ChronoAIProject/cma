//! Typed capture of resolved startup settings and their safe wire representation.
#![forbid(unsafe_code)]

mod canonical;
mod descriptor;
mod lookup;
mod observation;
pub mod readback;
mod redaction;
mod snapshot;
#[cfg(test)]
mod tests;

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
