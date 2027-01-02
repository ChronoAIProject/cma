//! Revision links and the ordered writes of a retained allocated source.

use crate::{allocated_payload_rules::PayloadResourceFields, sandbox_usage::UsageEventKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("allocated_capture_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CaptureLink {
    pub previous: Option<u64>,
    pub gap: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_link_rule(
    fresh, previous, previous_end, revision, started, kind, &result,
)))]
pub fn capture_link(
    fresh: bool,
    previous: u64,
    previous_end: u64,
    revision: u64,
    started: u64,
    kind: &UsageEventKind,
) -> CaptureLink {
    if fresh {
        return CaptureLink {
            previous: None,
            gap: false,
        };
    }
    CaptureLink {
        previous: Some(previous),
        gap: previous.checked_add(1) != Some(revision)
            || previous_end != started
            || matches!(kind, UsageEventKind::Baseline),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CaptureWrite {
    Source,
    StreamInsert,
    StreamReplace,
    CompletenessFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureWrites {
    pub steps: [CaptureWrite; 3],
    pub revision: u64,
    pub ended: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_writes_rule(fresh, revision, ended, &result)))]
pub fn capture_writes(fresh: bool, revision: u64, ended: u64) -> CaptureWrites {
    let stream = if fresh {
        CaptureWrite::StreamInsert
    } else {
        CaptureWrite::StreamReplace
    };
    CaptureWrites {
        steps: [
            CaptureWrite::Source,
            stream,
            CaptureWrite::CompletenessFence,
        ],
        revision,
        ended,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureParentFields<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub namespace: &'a str,
    pub issuer: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_parent_fields_rule(
    sandbox, owner, namespace, issuer, &result,
)))]
pub fn capture_parent_fields<'a>(
    sandbox: &'a str,
    owner: &'a str,
    namespace: &'a str,
    issuer: &'a str,
) -> CaptureParentFields<'a> {
    CaptureParentFields {
        sandbox,
        owner,
        namespace,
        issuer,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_key_fields_rule(sandbox, namespace, created_at, result)))]
pub fn capture_key_fields<'a>(
    sandbox: &'a str,
    namespace: &'a str,
    created_at: u64,
) -> (&'a str, &'a str, u64) {
    (sandbox, namespace, created_at)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureHome<'a> {
    pub released: bool,
    pub receipt: Option<(&'a str, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_resource_fields_rule(runtime, home, &result)))]
pub fn capture_resource_fields<'a>(
    runtime: Option<(&'a str, Option<u64>)>,
    home: Option<CaptureHome<'a>>,
) -> PayloadResourceFields<'a> {
    let (runtime_id, runtime_generation) = match runtime {
        Some((id, generation)) => (Some(id), generation),
        None => (None, None),
    };
    let (home_id, home_generation) = match home {
        Some(CaptureHome {
            released: false,
            receipt: Some((id, generation)),
        }) => (Some(id), Some(generation)),
        _ => (None, None),
    };
    PayloadResourceFields {
        runtime_id,
        runtime_generation,
        home_id,
        home_generation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureResources<T> {
    pub retained: T,
    pub successor: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_resources_rule(previous, current, &result)))]
pub fn capture_resources<T>(previous: T, current: T) -> CaptureResources<T> {
    CaptureResources {
        retained: previous,
        successor: current,
    }
}
