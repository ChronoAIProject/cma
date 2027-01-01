//! What an operator may change on a stored pool target, and how a repeated request is answered.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::{
    selection::SelectedPoolShape,
    warm_pool::{
        decide_admission, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
        WarmPoolAdmissionState, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
        MAX_TARGET_REPLICAS,
    },
};

#[cfg(verus_keep_ghost)]
include!("operator_write_spec.rs");

/// The names that every operator request carries. Only the key may be absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OperatorRequest<'a> {
    pub subject: &'a str,
    pub route: &'a str,
    pub key: Option<&'a str>,
    pub pool: &'a str,
    pub operation: &'a str,
    pub owner: &'a str,
}

/// How a request is answered whose key is stored already.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorReplay {
    /// The key belongs to another request.
    OtherRequest,
    /// The first request has ended, so its outcome is repeated.
    Settled,
    /// The first request still runs.
    Accepted,
}

/// The stored fields of a target that a change of its size reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredSize {
    pub status: WarmPoolStatus,
    pub mode: WarmPoolMode,
    pub revision: u64,
    pub replicas: u32,
}

/// What follows from the stored target alone.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeStart {
    OtherRevision,
    NotWritable,
    /// Write the size without a look at the lane.
    Write {
        replicas: u32,
    },
    /// The lane decides whether this target may change its size.
    AskLane {
        replicas: u32,
    },
}

/// What the lane says about a new size.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeSelection {
    /// The selected target gets a new size, so the lane publishes it first.
    Publish,
    /// The lane stays as it is.
    Keep,
    NotWritable,
}

/// The target that the lane names as its selected one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ServingPool<'a> {
    pub target: &'a WarmPoolTarget,
    pub image: &'a str,
}

/// The next step before an operator selects a pool.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionStep {
    /// The lane and its selected target contradict each other.
    Ambiguous,
    /// The lane serves another image.
    OtherImage,
    /// Nothing serves from the lane's slot, so a custom pool may serve instead.
    FindCustomPool,
    Select,
}

/// How the stored shape of an existing target compares with the selected configuration.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredShape {
    Configuration {
        same: bool,
    },
    Binding {
        same_digest: bool,
        same_spec: bool,
        same_policy: bool,
    },
    Missing,
}

/// Rule — An operator request names its subject, route, pool, operation and owner, and its key if it has one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures operator_request_rule(request, r)))]
pub fn operator_request_complete(request: &OperatorRequest<'_>) -> bool {
    !request.subject.is_empty()
        && !request.route.is_empty()
        && !matches!(request.key, Some(key) if key.is_empty())
        && !request.pool.is_empty()
        && !request.operation.is_empty()
        && !request.owner.is_empty()
}

/// Rule — A stored key answers only the request it was stored with, and repeats the outcome once there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures operator_replay_rule(stored, asked, settled, r)))]
pub fn operator_replay(stored: &str, asked: &str, settled: bool) -> OperatorReplay {
    if stored != asked {
        OperatorReplay::OtherRequest
    } else if settled {
        OperatorReplay::Settled
    } else {
        OperatorReplay::Accepted
    }
}

/// Rule — Only a preparing or active target takes a new size within the limit, and a target without spares only zero.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures resize_admitted_rule(state, replicas, r)))]
pub fn resize_admitted(state: WarmPoolAdmissionState, replicas: u32) -> bool {
    let request = WarmPoolAdmissionRequest::Resize {
        target_replicas: replicas,
    };
    matches!(
        decide_admission(state, request),
        WarmPoolAdmissionDecision::Admit
    )
}

/// Rule — The expected revision comes first, then the admission of the size. Only a request with its own size asks the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures resize_start_rule(stored, expected, wanted, r)))]
pub fn resize_start(stored: StoredSize, expected: Option<u64>, wanted: Option<u32>) -> ResizeStart {
    if matches!(expected, Some(revision) if revision != stored.revision) {
        return ResizeStart::OtherRevision;
    }
    let replicas = match wanted {
        Some(wanted) => wanted,
        None => stored.replicas,
    };
    let state = WarmPoolAdmissionState::new(stored.status, stored.mode);
    let request = WarmPoolAdmissionRequest::Resize {
        target_replicas: replicas,
    };
    if !matches!(
        decide_admission(state, request),
        WarmPoolAdmissionDecision::Admit
    ) {
        return ResizeStart::NotWritable;
    }
    if wanted.is_some()
        && matches!(
            stored.status,
            WarmPoolStatus::Preparing | WarmPoolStatus::Active
        )
    {
        ResizeStart::AskLane { replicas }
    } else {
        ResizeStart::Write { replicas }
    }
}

/// Rule — The selected target is published with its new size. Another target may only go to zero, and only a custom one.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures resize_selection_rule(selected, pool, mode, stored, replicas, r)))]
pub fn resize_selection(
    selected: Option<&str>,
    pool: &str,
    mode: WarmPoolMode,
    stored: Option<u32>,
    replicas: u32,
) -> ResizeSelection {
    if matches!(selected, Some(selected) if selected == pool) {
        if matches!(stored, Some(stored) if stored == replicas) {
            ResizeSelection::Keep
        } else {
            ResizeSelection::Publish
        }
    } else if replicas > 0 || !matches!(mode, WarmPoolMode::OperatorCustom) {
        ResizeSelection::NotWritable
    } else {
        ResizeSelection::Keep
    }
}

/// Rule — A selected pool has an image and at least one spare, up to the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selected_size_rule(image, replicas, r)))]
pub fn selected_size_valid(image: &str, replicas: u32) -> bool {
    !image.is_empty() && replicas >= 1 && replicas <= MAX_TARGET_REPLICAS
}

/// Rule — The serving target must be the lane's default, have its image and be preparing or active. Then another image refuses. A lane without spares looks for a custom pool.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selection_step_rule(lane, active_image, serving, image, r)))]
pub fn selection_step(
    lane: WarmPoolLane,
    active_image: Option<&str>,
    serving: Option<ServingPool<'_>>,
    image: &str,
) -> SelectionStep {
    if let Some(serving) = &serving {
        let agrees = serving.target.lane().is_machine() == lane.is_machine()
            && matches!(serving.target.mode, WarmPoolMode::LaneDefault)
            && matches!(active_image, Some(active) if active == serving.image)
            && matches!(
                serving.target.status,
                WarmPoolStatus::Preparing | WarmPoolStatus::Active
            );
        if !agrees {
            return SelectionStep::Ambiguous;
        }
    }
    if matches!(active_image, Some(active) if active != image) {
        return SelectionStep::OtherImage;
    }
    match serving {
        Some(serving) if serving.target.target_replicas > 0 => SelectionStep::Select,
        _ => SelectionStep::FindCustomPool,
    }
}

/// Rule — The configuration is the one of the requested pool and image, and has CPU and memory.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures selected_configuration_rule(shape, pool, image, r)))]
pub fn selected_configuration_agrees(
    shape: &SelectedPoolShape<'_>,
    pool: &str,
    image: &str,
) -> bool {
    shape.id == pool && shape.image == image && shape.cpu_millis > 0 && shape.memory_mib > 0
}

/// Rule — An existing target is selected again only on its own lane, while it can serve, and with the same shape.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures existing_pool_rule(lane, target, shape, r)))]
pub fn existing_pool_agrees(
    lane: WarmPoolLane,
    target: &WarmPoolTarget,
    shape: StoredShape,
) -> bool {
    target.lane().is_machine() == lane.is_machine()
        && matches!(
            target.status,
            WarmPoolStatus::Preparing | WarmPoolStatus::Active
        )
        && match shape {
            StoredShape::Configuration { same } => same,
            StoredShape::Binding {
                same_digest,
                same_spec,
                same_policy,
            } => same_digest && same_spec && same_policy,
            StoredShape::Missing => false,
        }
}

/// Rule — The stored shape of the replaced pool names that pool and its image.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures replaced_pool_rule(digest, shape_image, pool, image, r)))]
pub fn replaced_pool_agrees(digest: &str, shape_image: &str, pool: &str, image: &str) -> bool {
    digest == pool && shape_image == image
}
