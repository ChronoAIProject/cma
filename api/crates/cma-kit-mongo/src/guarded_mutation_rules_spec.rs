verus! {

pub open spec fn lifecycle_update_operator_result(
    operator: Seq<u8>, document: bool, action: LifecycleUpdateOperator,
) -> bool {
    let update = operator.len() > 0 && operator[0] == b'$';
    &&& (action is InvalidDocument <==> !document)
    &&& (action is InvalidOperator <==> document && !update)
    &&& (action is ReadFields <==> document && update)
}

pub open spec fn lifecycle_path_contains_spec(parent: Seq<u8>, path: Seq<u8>) -> bool {
    &&& parent.len() <= path.len()
    &&& (parent.len() < path.len() ==> path[parent.len() as int] == b'.')
    &&& forall |i: int| 0 <= i < parent.len() ==> parent[i] == path[i]
}

pub open spec fn lifecycle_path_contains_result(
    parent: Seq<u8>, path: Seq<u8>, contains: bool,
) -> bool {
    &&& (contains ==> lifecycle_path_contains_spec(parent, path))
    &&& (lifecycle_path_contains_spec(parent, path) ==> contains)
}

pub open spec fn lifecycle_update_hits(
    operator: &str, path: &[u8], destination: Option<&[u8]>, protected: &[u8],
) -> bool {
    ||| lifecycle_path_contains_spec(protected@, path@)
    ||| lifecycle_path_contains_spec(path@, protected@)
    ||| operator@ == "$rename"@ && (destination matches Some(dest) && (
        lifecycle_path_contains_spec(protected@, dest@) || lifecycle_path_contains_spec(dest@, protected@)
    ))
}

pub open spec fn lifecycle_mutation_touches_result(
    operator: &str, path: &[u8], destination: Option<&[u8]>, protected: Seq<&[u8]>, hit: bool,
) -> bool {
    hit <==> exists |i: int| 0 <= i < protected.len()
        && lifecycle_update_hits(operator, path, destination, #[trigger] protected[i])
}

pub open spec fn lifecycle_guarded_reply_result(
    observation: LifecycleWriteObservation, reply: LifecycleWriteReply,
) -> bool {
    &&& (reply is Applied <==> (observation matches LifecycleWriteObservation::Matched(count) && count > 0))
    &&& (reply is ReadFence <==> observation == LifecycleWriteObservation::Matched(0))
    &&& (reply is Stale <==> observation == LifecycleWriteObservation::Fence(LifecycleFenceRead::Stale))
    &&& (reply is Superseded <==> (observation matches LifecycleWriteObservation::Fence(fence) && !(fence is Stale)))
}

pub open spec fn lifecycle_preemption_source_result(
    status: Option<Option<&str>>, terminal: [&str; 3], read: bool,
) -> bool {
    let terminal_status = status matches Some(Some(status))
        && (status@ == terminal@[0]@ || status@ == terminal@[1]@ || status@ == terminal@[2]@);
    &&& (read ==> status is Some && !terminal_status)
    &&& (status is Some && !terminal_status ==> read)
}

pub open spec fn lifecycle_stored_fence_result(
    observation: LifecycleLeaseObservation, result: Result<Option<i64>, LifecycleFenceInvalid>,
) -> bool {
    match result {
        Ok(None) => observation is Vacant,
        Ok(Some(fence)) => observation == LifecycleLeaseObservation::Document(Some(fence)) && fence >= 0,
        Err(LifecycleFenceInvalid::Envelope) => observation is InvalidEnvelope,
        Err(LifecycleFenceInvalid::Field) => observation == LifecycleLeaseObservation::Document(None),
        Err(LifecycleFenceInvalid::Negative) => observation matches LifecycleLeaseObservation::Document(Some(fence)) && fence < 0,
    }
}

}
