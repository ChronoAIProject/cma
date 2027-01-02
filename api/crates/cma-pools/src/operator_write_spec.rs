use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn operator_request_rule(request: &OperatorRequest<'_>, complete: bool) -> bool {
    complete <==> {
        &&& request.subject@.len() > 0 && request.route@.len() > 0
        &&& (request.key matches Some(key) ==> key@.len() > 0)
        &&& request.pool@.len() > 0 && request.operation@.len() > 0 && request.owner@.len() > 0
    }
}

pub open spec fn operator_replay_rule(stored: &str, asked: &str, settled: bool, answer: OperatorReplay) -> bool {
    match answer {
        OperatorReplay::OtherRequest => stored@ != asked@,
        OperatorReplay::Settled => stored@ == asked@ && settled,
        OperatorReplay::Accepted => stored@ == asked@ && !settled,
    }
}

/// A target takes this size: it can serve, the size is in the limit, and a cold pool keeps no spares.
pub open spec fn size_fits(state: WarmPoolAdmissionState, replicas: u32) -> bool {
    &&& state.status is Preparing || state.status is Active
    &&& replicas <= 1000
    &&& state.mode is OnDemandCold ==> replicas == 0
    &&& !state.violates_lane_minimum_replicas
}

pub open spec fn resize_admitted_rule(state: WarmPoolAdmissionState, replicas: u32, admitted: bool) -> bool {
    admitted <==> size_fits(state, replicas)
}

pub open spec fn stored_size_fits(stored: StoredSize, replicas: u32) -> bool {
    &&& stored.status is Preparing || stored.status is Active
    &&& replicas <= 1000
    &&& stored.mode is OnDemandCold ==> replicas == 0
}

pub open spec fn resize_start_rule(
    stored: StoredSize, expected: Option<u64>, wanted: Option<u32>, start: ResizeStart,
) -> bool {
    let current = expected matches Some(revision) ==> revision == stored.revision;
    let replicas = if wanted is Some { wanted->0 } else { stored.replicas };
    start == if !current {
        ResizeStart::OtherRevision
    } else if !stored_size_fits(stored, replicas) {
        ResizeStart::NotWritable
    } else if wanted is Some {
        ResizeStart::AskLane { replicas }
    } else {
        ResizeStart::Write { replicas }
    }
}

pub open spec fn resize_selection_rule(
    selected: Option<&str>, pool: &str, mode: WarmPoolMode, stored: Option<u32>, replicas: u32,
    answer: ResizeSelection,
) -> bool {
    let serves = selected is Some && selected->0@ == pool@;
    match answer {
        ResizeSelection::Publish => serves && stored != Some(replicas),
        ResizeSelection::NotWritable => !serves && (replicas > 0 || !(mode is OperatorCustom)),
        ResizeSelection::Keep => if serves {
            stored == Some(replicas)
        } else {
            replicas == 0 && mode is OperatorCustom
        },
    }
}

pub open spec fn selected_size_rule(image: &str, replicas: u32, valid: bool) -> bool {
    valid <==> image@.len() > 0 && 1 <= replicas <= 1000
}

/// The target can serve its lane now.
pub open spec fn can_serve(lane: WarmPoolLane, target: &WarmPoolTarget) -> bool {
    &&& target.lane_machine == (lane is Machine)
    &&& target.status is Preparing || target.status is Active
}

pub open spec fn names_serving_pool(
    lane: WarmPoolLane, active_image: Option<&str>, serving: &ServingPool<'_>,
) -> bool {
    &&& can_serve(lane, serving.target) && serving.target.mode is LaneDefault
    &&& active_image is Some && active_image->0@ == serving.image@
}

pub open spec fn selection_step_rule(
    lane: WarmPoolLane, active_image: Option<&str>, serving: Option<ServingPool<'_>>, image: &str,
    step: SelectionStep,
) -> bool {
    let sound = serving matches Some(serving) ==> names_serving_pool(lane, active_image, &serving);
    let same_image = active_image matches Some(active) ==> active@ == image@;
    let spares = serving is Some && serving->0.target.target_replicas > 0;
    step == if !sound {
        SelectionStep::Ambiguous
    } else if !same_image {
        SelectionStep::OtherImage
    } else if spares {
        SelectionStep::Select
    } else {
        SelectionStep::FindCustomPool
    }
}

pub open spec fn selected_configuration_rule(
    shape: &SelectedPoolShape<'_>, pool: &str, image: &str, agrees: bool,
) -> bool {
    agrees <==> {
        &&& shape.id@ == pool@ && shape.image@ == image@
        &&& shape.cpu_millis > 0 && shape.memory_mib > 0
    }
}

pub open spec fn same_shape(shape: StoredShape) -> bool {
    match shape {
        StoredShape::Configuration { same } => same,
        StoredShape::Binding { same_digest, same_spec, same_policy } => same_digest && same_spec && same_policy,
        StoredShape::Missing => false,
    }
}

pub open spec fn existing_pool_rule(
    lane: WarmPoolLane, target: &WarmPoolTarget, shape: StoredShape, agrees: bool,
) -> bool {
    agrees <==> can_serve(lane, target) && same_shape(shape)
}

pub open spec fn replaced_pool_rule(digest: &str, shape_image: &str, pool: &str, image: &str, agrees: bool) -> bool {
    agrees <==> digest@ == pool@ && shape_image@ == image@
}

}
