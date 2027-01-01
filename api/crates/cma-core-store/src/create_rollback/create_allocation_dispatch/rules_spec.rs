use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
    /// The name of an allocation that has neither a claim nor a controller.
    pub open spec fn unclaimed_allocation(target: &QuiescenceTarget) -> Option<Seq<char>> {
        match *target {
            QuiescenceTarget::Allocation { allocation_id, claim: None, controller: None } => Some(allocation_id@),
            _ => None,
        }
    }

    pub open spec fn cold_allocation_target_rule(
        resource: &OperationResource, target: &QuiescenceTarget, allocation: Option<&str>,
    ) -> bool {
        &&& allocation is Some <==> *resource is Sandbox && unclaimed_allocation(target) is Some
        &&& allocation is Some ==> unclaimed_allocation(target) == Some(allocation->0@)
    }

    pub open spec fn cold_dispatch_identity_rule(
        context: &ColdDispatchContext<'_>,
        qualified: Result<ColdDispatch<'_>, ColdDispatchRefusal>,
    ) -> bool {
        let allocation = unclaimed_allocation(context.target);
        let eligible = *context.resource is Sandbox && allocation is Some
            && cold_allocation_name_rule(context.sandbox_id.spec_bytes(), encode_utf8(allocation->0))
            && context.kind is ProvisionSandbox
            && context.operation_id@.len() > 0
            && 0 < context.originating_fence <= context.write_fence
            && context.runtime_generation > 0;
        let origin_fits = context.originating_fence as int <= i64::MAX as int;
        let generation_fits = context.runtime_generation as int <= i64::MAX as int;
        match qualified {
            Err(ColdDispatchRefusal::Invalid) => !eligible,
            Err(ColdDispatchRefusal::OriginFence) => eligible && !origin_fits,
            Err(ColdDispatchRefusal::RuntimeGeneration) => eligible && origin_fits && !generation_fits,
            Ok(dispatch) => {
                &&& eligible && origin_fits && generation_fits
                &&& (dispatch.sandbox_id@, dispatch.allocation_id@, dispatch.operation_id@,
                    dispatch.originating_fence, dispatch.runtime_generation)
                    == (context.sandbox_id@, allocation->0, context.operation_id@,
                        context.originating_fence, context.runtime_generation)
                &&& dispatch.bson_origin_fence as int == context.originating_fence as int
                &&& dispatch.bson_runtime_generation as int == context.runtime_generation as int
            },
        }
    }

    pub open spec fn cold_allocation_name_rule(sandbox: Seq<u8>, allocation: Seq<u8>) -> bool {
        &&& allocation.len() == sandbox.len() + 4
        &&& allocation[0] == 115 && allocation[1] == 98
            && allocation[2] == 120 && allocation[3] == 45
        &&& forall|i: int| 0 <= i < sandbox.len() ==> #[trigger] sandbox[i] == allocation[i + 4]
    }

    pub open spec fn cold_allocation_name_result(
        sandbox: Seq<u8>, allocation: Seq<u8>, matches: bool,
    ) -> bool {
        matches <==> cold_allocation_name_rule(sandbox, allocation)
    }

    pub open spec fn journaled_marker_rule(
        dispatch: ColdDispatch<'_>, marker: &AllocationMarker<'_>,
    ) -> bool {
        &&& marker.dispatch == dispatch
        &&& marker.version matches Some(version)
        &&& version.field@ == "provider_post_version"@ && version.value == 1
    }

    pub open spec fn allocation_marker_forms_rule(
        dispatch: ColdDispatch<'_>, forms: &[AllocationMarker<'_>; 2],
    ) -> bool {
        &&& forms@[0].dispatch == dispatch && forms@[0].version is None
        &&& journaled_marker_rule(dispatch, &forms@[1])
    }

    pub open spec fn provider_live_authority_rule(
        phase: OpExecPhase, dispatch: ColdDispatch<'_>, authority: &ProviderLiveAuthority<'_>,
    ) -> bool {
        &&& authority.phase == phase
        &&& authority.status@ == "provisioning"@ && authority.require_live_lease
        &&& authority.marker_path@ == "$op_create_allocation_dispatch"@
        &&& journaled_marker_rule(dispatch, &authority.marker)
    }

    pub open spec fn provider_receipt_authority_rule(
        dispatch: ColdDispatch<'_>, authority: &ProviderReceiptAuthority<'_>,
    ) -> bool {
        let terms = authority.terms@;
        &&& authority.sandbox_path@ == "_id"@ && authority.sandbox_id@ == dispatch.sandbox_id@
        &&& (terms[0] matches ReceiptEquality::Status { path, value }
            && path@ == "$status"@ && value@ == "provisioning"@)
        &&& (terms[1] matches ReceiptEquality::Marker { path, marker }
            && path@ == "$op_create_allocation_dispatch"@ && journaled_marker_rule(dispatch, &marker))
        &&& (terms[2] matches ReceiptEquality::Operation { path, id }
            && path@ == "$op_lease.op_id"@ && id@ == dispatch.operation_id@)
    }

    pub open spec fn allocation_identity_fields(identity: &AllocationIdentity<'_>)
        -> (Seq<char>, Seq<char>, Seq<char>, u64, u64)
    {
        (identity.sandbox_id@, identity.allocation_id@, identity.operation_id@,
            identity.originating_fence, identity.runtime_generation)
    }

    pub open spec fn allocation_identity_match_rule(
        expected: &AllocationIdentity<'_>, actual: &AllocationIdentity<'_>, matches: bool,
    ) -> bool {
        matches <==> allocation_identity_fields(expected) == allocation_identity_fields(actual)
    }

    pub open spec fn provider_post_identity_rule(
        original: &ProviderPostIdentity<'_>, observed: Option<ProviderPostIdentity<'_>>, matches: bool,
    ) -> bool {
        matches <==> match observed {
            None => true,
            Some(post) => allocation_identity_fields(&original.allocation)
                == allocation_identity_fields(&post.allocation)
                && (original.scope@, original.namespace@, original.is_claim, original.name@, original.request_digest@)
                    == (post.scope@, post.namespace@, post.is_claim, post.name@, post.request_digest@),
        }
    }

    pub open spec fn provider_post_read_rule(
        claim: bool, expected_runtime: Option<Option<&str>>, read: &ProviderPostRead<'_>,
    ) -> bool {
        &&& read.claim == claim && read.post_root@ == "op_create_provider_posts"@
        &&& claim ==> (read.entry@, read.projection@) == ("claim"@, "op_create_provider_posts.claim"@)
        &&& !claim ==> (read.entry@, read.projection@) == ("sandbox"@, "op_create_provider_posts.sandbox"@)
        &&& read.include_field == 1 && read.max_seconds == 2
        &&& match expected_runtime {
            None => read.runtime is None,
            Some(expected) => read.runtime matches Some(guard)
                && guard.path@ == "$record.runtime.runtime_id"@ && guard.expected == expected,
        }
    }

    pub open spec fn provider_journal_slot_rule<T>(slot: JournalSlot<T>, result: Result<Option<T>, ()>) -> bool {
        &&& slot is Missing ==> result == Ok(None)
        &&& slot is NonDocument ==> result == Err(())
        &&& slot matches JournalSlot::Document(document) ==> result == Ok(Some(document))
    }

    pub open spec fn provider_journal_record_rule<T>(
        expected: &AllocationIdentity, actual: &AllocationIdentity,
        requested_claim: bool, stored_claim: bool, refused: bool, object: Option<&T>, accepted: bool,
    ) -> bool {
        accepted <==> allocation_identity_fields(expected) == allocation_identity_fields(actual)
            && requested_claim == stored_claim && !(refused && object.is_some())
    }

    pub open spec fn provider_receipt_update_rule<P, O>(
        claim: bool, post: &P, observed: Option<&O>, update: &ProviderReceiptUpdate<'_, P, O>,
    ) -> bool {
        let (post_key, object_key, refusal_key) = if claim {
            ("$op_create_provider_posts.claim.post"@, "op_create_provider_posts.claim.object"@,
                "op_create_provider_posts.claim.refused"@)
        } else {
            ("$op_create_provider_posts.sandbox.post"@, "op_create_provider_posts.sandbox.object"@,
                "op_create_provider_posts.sandbox.refused"@)
        };
        &&& update.post == post && update.observed == observed
        &&& update.post_path@ == post_key
        &&& (observed is Some) ==> update.other_outcome@ == refusal_key && update.target@ == object_key
        &&& (observed is None) ==> update.other_outcome@ == object_key && update.target@ == refusal_key
    }

    pub open spec fn provider_receipt_write_rule(
        modified: u64, expected_uid: Option<&str>, next: ProviderReceiptWrite<'_>,
    ) -> bool {
        &&& (next is Applied) <==> modified == 1
        &&& (next matches ProviderReceiptWrite::ReadExisting { expected_uid: uid } ==> uid == expected_uid)
    }

    pub open spec fn provider_receipt_matches_rule(
        expected_uid: Option<&str>, stored: Option<ProviderReceiptObservation<'_>>, matches: bool,
    ) -> bool {
        matches <==> match stored {
            None => false,
            Some(row) => match expected_uid {
                None => row.refused,
                Some(uid) => row.object matches Some(recorded) && recorded@ == uid@,
            },
        }
    }

    pub open spec fn provider_send_phase_rule(phase: OpExecPhase, open: bool) -> bool {
        open <==> phase is Executing
    }

    pub open spec fn provider_send_update_rule<P>(
        claim: bool, post: &P, renewal_tick_ms: i64, update: &ProviderSendUpdate<'_, P>,
    ) -> bool {
        &&& update.post == post
        &&& claim ==> (update.slot@, update.entry@) == ("op_create_provider_posts.claim"@, "claim"@)
        &&& !claim ==> (update.slot@, update.entry@) == ("op_create_provider_posts.sandbox"@, "sandbox"@)
        &&& (update.journal_field@, update.journal_path@) ==
            ("op_create_provider_posts"@, "$op_create_provider_posts"@)
        &&& (update.missing_type@, update.object_type@) == ("missing"@, "object"@)
        &&& (update.server_time@, update.deadline_path@, update.lease_expiry_path@) ==
            ("$$NOW"@, "$op_lease.deadline_at_ms"@, "$op_lease.lease_until_ms"@)
        &&& update.strict_before@ == "$lt"@
        &&& update.renewal_tick_ms == renewal_tick_ms
    }

    pub open spec fn provider_send_ack_rule(
        modified: u64, matched: u64, next: SendAcknowledgement,
    ) -> bool {
        &&& (next is Send) <==> modified == 1
        &&& (next is RenewLease) <==> modified != 1 && matched == 1
        &&& (next is ReadExistingPost) <==> modified != 1 && matched != 1
    }

    pub open spec fn provider_post_replay_rule<T>(
        stored: Option<ProviderSendObservation<T>>, replay: ProviderPostReplay<T>,
    ) -> bool {
        match stored {
            None => replay is Closed,
            Some(record) => if record.refused {
                replay is Refused
            } else {
                replay matches ProviderPostReplay::Observe { object } && object == record.object
            },
        }
    }

    pub open spec fn fenced_post_phase_rule(phase: OpExecPhase, open: bool) -> bool {
        open <==> phase is FencingRollback
    }

    pub open spec fn fenced_post_custody_rule(
        current: &FencedPostCustody<'_>, requested: &FencedPostCustody<'_>, matches: bool,
    ) -> bool {
        matches <==> (
            allocation_identity_fields(&current.allocation), current.owner_member@,
            current.owner_epoch, current.write_fence,
        ) == (
            allocation_identity_fields(&requested.allocation), requested.owner_member@,
            requested.owner_epoch, requested.write_fence,
        )
    }

    pub open spec fn fenced_post_runtime_rule<T>(
        current_key: &str, request_key: &str, original: &Option<T>, runtime: Option<&Option<T>>,
    ) -> bool {
        &&& runtime.is_some() <==> current_key@ == request_key@
        &&& runtime is Some ==> runtime->0 == original
    }

    pub open spec fn cleanup_claim_uid_rule(
        object_uid: &str, cleanup_uid: Option<&str>, matches: bool,
    ) -> bool {
        matches <==> cleanup_uid is Some && cleanup_uid->0@ == object_uid@
    }

    pub open spec fn retained_checkpoint_cleanup_rule<C>(
        expected: &CheckpointPost<'_>,
        observed: Option<(CheckpointPost<'_>, &Option<C>)>,
        cleanup: Option<&Option<C>>,
    ) -> bool {
        match observed {
            None => cleanup is None,
            Some((record, previous)) => {
                let objects_match = match (expected.object, record.object) {
                    (None, None) => true,
                    (Some((uid, version)), Some((found_uid, found_version))) =>
                        (uid@, version@) == (found_uid@, found_version@),
                    _ => false,
                };
                let same = provider_post_identity_rule(&expected.post, Some(record.post), true)
                    && expected.refused == record.refused && objects_match;
                &&& (cleanup is Some) <==> same
                &&& (cleanup is Some) ==> cleanup->0 == previous
            },
        }
    }

    pub open spec fn claim_cleanup_update_rule<P, O, C>(
        post: &P, object: &O, previous: &Option<C>, replacement: &C,
        update: &ClaimCleanupUpdate<'_, P, O, C>,
    ) -> bool {
        &&& update.post_path@ == "$op_create_provider_posts.claim.post"@ && update.post == post
        &&& update.object_path@ == "$op_create_provider_posts.claim.object"@ && update.object == object
        &&& update.cleanup_path@ == "$op_create_provider_posts.claim.claim_cleanup"@ && update.previous == previous
        &&& update.replacement_field@ == "op_create_provider_posts.claim.claim_cleanup"@
        &&& update.replacement == replacement
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_write_rule<'a, C, O, F: FnOnce(&'a Option<C>, &'a Option<C>) -> bool>(
        expected: &CheckpointPost<'_>, observed: Option<(CheckpointPost<'_>, &'a Option<C>)>, prior: &'a Option<C>,
        same_cleanup: F, object: Option<(O, &str)>, claim_uid: Option<&str>, write: CheckpointWrite<O>,
    ) -> bool {
        let names_object = object matches Some((_, uid)) && claim_uid matches Some(claimed) && claimed@ == uid@;
        match observed {
            None => write is Superseded,
            Some((record, found)) => if !retained_checkpoint_cleanup_rule(expected, observed, Some(found)) {
                write is Superseded
            } else {
                exists|same: bool| #[trigger] same_cleanup.ensures((found, prior), same) && match write {
                    CheckpointWrite::Superseded => !same,
                    CheckpointWrite::Invalid => same && !names_object,
                    CheckpointWrite::Write(chosen) => same && names_object && chosen == (object->0).0,
                }
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn checkpoint_write_one_answer<'a, C, F: FnOnce(&'a Option<C>, &'a Option<C>) -> bool>(
        expected: &CheckpointPost<'_>, observed: Option<(CheckpointPost<'_>, &'a Option<C>)>, prior: &'a Option<C>, same_cleanup: F,
    ) -> bool {
        match observed {
            Some((_, found)) if retained_checkpoint_cleanup_rule(expected, observed, Some(found)) => {
                &&& same_cleanup.requires((found, prior))
                &&& exists |answer: bool| #[trigger] same_cleanup.ensures((found, prior), answer)
                &&& forall |one: bool, other: bool|
                    #[trigger] same_cleanup.ensures((found, prior), one) && #[trigger] same_cleanup.ensures((found, prior), other)
                        ==> one == other
            },
            _ => true,
        }
    }
}
