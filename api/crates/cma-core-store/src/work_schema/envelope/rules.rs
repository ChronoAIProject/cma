//! Decide the ordinary-work envelope versions and the retained operation fields.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The first envelope, written before work could be renewed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ORDINARY_VERSION: i64 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RENEWED_VERSION: i64 = 3;
/// Version four is the first envelope that may contain the strict warm
/// installation proof. Older renewed readers must refuse it before decoding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PREPARED_VERSION: i64 = 4;
/// Custom image and scoped migration authority require compatible readers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNTIME_MIGRATION_VERSION: i64 = 5;
/// The Sandbox record contains authoritative image-selection provenance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RUNTIME_IMAGE_ORIGIN_VERSION: i64 = 6;
/// An explicitly selected image can carry managed Machine release authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MANAGED_MACHINE_ORIGIN_VERSION: i64 = 7;

/// The record fields that select the writer version of a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WriterFields {
    pub machine_lane: bool,
    pub image_origin: bool,
    pub migration: bool,
    pub renewed: bool,
    pub prepared: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredProtocol {
    Absent,
    Renewed,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredOrigin {
    Absent,
    Image,
    Machine,
    Unknown,
}

/// The stored version and the markers of the record below it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredEnvelope {
    pub version: i64,
    pub protocol: StoredProtocol,
    pub origin: StoredOrigin,
    pub prepared: bool,
    pub migration: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvelopeReading {
    Accepted,
    OriginDisagrees,
    WriterDisagrees,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GenerationColumn {
    Unprojected,
    Empty,
    Generation(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredGeneration {
    Absent,
    Null,
    Integer(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredText {
    Absent,
    Blank,
    Text,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredFlag {
    Absent,
    Set(bool),
    Other,
}

// Rule — A prepared installation takes version four. Only then does renewed work take version three.
#[cfg_attr(verus_keep_ghost, verus_spec(version => ensures work_version_rule(renewed, prepared, version)))]
pub fn work_version(renewed: bool, prepared: bool) -> i64 {
    if prepared {
        PREPARED_VERSION
    } else if renewed {
        RENEWED_VERSION
    } else {
        ORDINARY_VERSION
    }
}

// Rule — A Sandbox takes the newest version that one of its fields requires.
#[cfg_attr(verus_keep_ghost, verus_spec(version => ensures sandbox_version_rule(fields, version)))]
pub fn sandbox_writer_version(fields: WriterFields) -> i64 {
    if fields.machine_lane {
        MANAGED_MACHINE_ORIGIN_VERSION
    } else if fields.image_origin {
        RUNTIME_IMAGE_ORIGIN_VERSION
    } else if fields.migration {
        RUNTIME_MIGRATION_VERSION
    } else {
        work_version(fields.renewed, fields.prepared)
    }
}

// Rule — A missing version, version two and every version after seven are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(supported => ensures supported_version_rule(version, supported)))]
pub fn version_is_supported(version: Option<i64>) -> bool {
    match version {
        Some(version) => {
            version == ORDINARY_VERSION
                || version == RENEWED_VERSION
                || version == PREPARED_VERSION
                || version == RUNTIME_MIGRATION_VERSION
                || version == RUNTIME_IMAGE_ORIGIN_VERSION
                || version == MANAGED_MACHINE_ORIGIN_VERSION
        }
        None => false,
    }
}

// Rule — Only the renewed protocol is known. Any other stored value is refused with the envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(protocol => ensures stored_protocol_rule(value, protocol)))]
pub fn stored_protocol(value: Option<&str>) -> StoredProtocol {
    match value {
        Some(value) => {
            if value == "renewed_v1" {
                StoredProtocol::Renewed
            } else {
                StoredProtocol::Unknown
            }
        }
        None => StoredProtocol::Unknown,
    }
}

// Rule — Two markers name a runtime image and one names a managed Machine. Any other value is unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures stored_origin_rule(value, origin)))]
pub fn stored_origin(value: Option<&str>) -> StoredOrigin {
    match value {
        Some(value) => {
            if value == "managed_desktop" || value == "user_selected" {
                StoredOrigin::Image
            } else if value == "managed_machine" {
                StoredOrigin::Machine
            } else {
                StoredOrigin::Unknown
            }
        }
        None => StoredOrigin::Unknown,
    }
}

// Rule — The origin marker is checked first, then the version against the work and lifecycle markers.
#[cfg_attr(verus_keep_ghost, verus_spec(reading => ensures envelope_rule(stored, reading)))]
pub fn envelope_reading(stored: StoredEnvelope) -> EnvelopeReading {
    let origin_agrees = if stored.version == RUNTIME_IMAGE_ORIGIN_VERSION {
        matches!(stored.origin, StoredOrigin::Image)
    } else if stored.version == MANAGED_MACHINE_ORIGIN_VERSION {
        matches!(stored.origin, StoredOrigin::Machine) && !stored.migration
    } else {
        matches!(stored.origin, StoredOrigin::Absent)
    };
    if !origin_agrees {
        return EnvelopeReading::OriginDisagrees;
    }
    let renewed = matches!(stored.protocol, StoredProtocol::Renewed);
    let writer_agrees = if stored.version == ORDINARY_VERSION {
        !renewed && !stored.prepared && !stored.migration
    } else if stored.version == RENEWED_VERSION {
        renewed && !stored.prepared && !stored.migration
    } else if stored.version == PREPARED_VERSION {
        stored.prepared && !stored.migration
    } else if stored.version == RUNTIME_MIGRATION_VERSION {
        stored.migration
    } else {
        stored.version == RUNTIME_IMAGE_ORIGIN_VERSION
            || stored.version == MANAGED_MACHINE_ORIGIN_VERSION
    };
    if !writer_agrees || matches!(stored.protocol, StoredProtocol::Unknown) {
        return EnvelopeReading::WriterDisagrees;
    }
    EnvelopeReading::Accepted
}

// Rule — Active projects the bound generation, Paused the high water. Other statuses project nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(column => ensures generation_column_rule(status, bound, high_water, column)))]
pub fn generation_column(
    status: SandboxStatus,
    bound: Option<u64>,
    high_water: u64,
) -> GenerationColumn {
    match status {
        SandboxStatus::Active => match bound {
            Some(generation) => GenerationColumn::Generation(generation),
            None => GenerationColumn::Empty,
        },
        SandboxStatus::Paused => GenerationColumn::Generation(high_water),
        _ => GenerationColumn::Unprojected,
    }
}

// Rule — A row without the column stays readable. A present column must hold the projected value.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures generation_agreement_rule(expected, stored, agrees)))]
pub fn generation_agrees(expected: Option<Option<i64>>, stored: StoredGeneration) -> bool {
    match (expected, stored) {
        (None, _) | (_, StoredGeneration::Absent) => true,
        (Some(Some(expected)), StoredGeneration::Integer(actual)) => expected == actual,
        (Some(None), StoredGeneration::Null) => true,
        _ => false,
    }
}

// Rule — The stored operation fence is an integer that is not negative.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stored_fence_rule(fence, allowed)))]
pub fn stored_fence_is_valid(fence: Option<i64>) -> bool {
    matches!(fence, Some(fence) if fence >= 0)
}

// Rule — A stored lease names its kind and its phase, each as a text.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures lease_fields_rule(kind, phase, named)))]
pub fn names_kind_and_phase(kind: bool, phase: bool) -> bool {
    kind && phase
}

// Rule — A lease names its operation and owner, and its first fence lies between one and the current fence.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures lease_identity_rule(operation, owner, fence, originating, complete)))]
pub fn lease_identity_is_complete(
    operation: &str,
    owner: &str,
    fence: u64,
    originating: u64,
) -> bool {
    !operation.is_empty()
        && !owner.is_empty()
        && fence != 0
        && originating != 0
        && originating <= fence
}

// Rule — An absent text stays absent. A text is kept, and a blank one only where the field allows it.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures envelope_text_rule(stored, blank_allowed, kept)))]
pub fn stored_text_is_kept(stored: StoredText, blank_allowed: bool) -> Option<bool> {
    match stored {
        StoredText::Absent => Some(false),
        StoredText::Text => Some(true),
        StoredText::Blank if blank_allowed => Some(true),
        _ => None,
    }
}

// Rule — An absent flag reads as false. Every value that is not a boolean is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(flag => ensures stored_flag_rule(stored, flag)))]
pub fn stored_flag_value(stored: StoredFlag) -> Option<bool> {
    match stored {
        StoredFlag::Absent => Some(false),
        StoredFlag::Set(value) => Some(value),
        StoredFlag::Other => None,
    }
}

// Rule — Only a filter for version one is widened to all supported versions.
#[cfg_attr(verus_keep_ghost, verus_spec(widened => ensures widened_version_rule(version, widened)))]
pub fn version_is_widened(version: Option<i64>) -> bool {
    matches!(version, Some(version) if version == ORDINARY_VERSION)
}

// Rule — Only Sandbox and Workspace rows carry this envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(carries => ensures envelope_collection_rule(collection, carries)))]
pub fn collection_has_envelope(collection: &str) -> bool {
    collection == "sandboxes" || collection == "workspaces"
}

// Rule — An envelope whose lifecycle cannot be read keeps the original error. A matching envelope returns the exact checked record; origin and writer discrepancies retain their own refusal reasons.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checked_envelope_record_result(reading, record, result)))]
pub fn checked_envelope_record<T>(
    reading: Result<EnvelopeReading, &'static str>,
    record: T,
) -> Result<T, &'static str> {
    match reading {
        Ok(EnvelopeReading::Accepted) => Ok(record),
        Ok(EnvelopeReading::OriginDisagrees) => {
            Err("runtime image origin disagrees with ordinary-work envelope")
        }
        Ok(EnvelopeReading::WriterDisagrees) => {
            Err("ordinary-work writer floor disagrees with envelope")
        }
        Err(error) => Err(error),
    }
}
