verus! {

pub open spec fn runtime_identity(runtime: RuntimeIdentity) -> (Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>) {
    (match runtime.boot { None => None, Some(boot) => Some(boot@) },
        runtime.id@, runtime.version@, runtime.generation, runtime.bound_at@)
}

pub open spec fn valid_record_evidence(e: &RecordEvidence, decision: DecisionKind) -> bool {
    let in_hot_path = e.hot.is_some();
    let runtime_delivered = e.delivered_runtime.is_some();
    let prerequisites = PhaseEvidence {
        hot_update: in_hot_path, pause: e.pause, grant: e.grant, revive: e.revive,
        credential: e.credential, runtime: runtime_delivered, notification: e.command.is_some(),
    };
    let custody = match e.hot {
        None => None,
        Some(hot) => Some(HotRuntimeEvidence {
            next_authority: hot.authority,
            provision_generation: hot.runtime.generation,
            delivered_runtime_matches_or_absent: match e.delivered_runtime {
                None => true,
                Some(runtime) => runtime_identity(runtime) == runtime_identity(hot.runtime),
            },
        }),
    };
    {
        &&& record_checks::record_revision_matches(e.revision, true)
        &&& record_checks::stored_identity_matches(e.id, e.calculated_id, e.retry_of, true)
        &&& record_checks::header_evidence_matches(e.header, e.conversation@, (e.created, e.updated), true)
        &&& phase::decision_fits_phase(e.phase, decision, e.approval_time, true)
        &&& phase::record_lease_fits(e.id, e.phase, e.lease, true)
        &&& phase::evidence_fits_phase(e.phase, prerequisites, true)
        &&& record_checks::delivered_runtime_matches(e.delivered_generation, runtime_delivered, true)
        &&& (e.notification.is_some() ==> {
            let intent = e.notification.unwrap();
            &&& record_checks::delivered_notification_phase(e.phase, in_hot_path, true)
            &&& phase::notification_history_fits(intent.attempt, intent.revision, intent.turn, intent.previous@.len() as usize, true)
            &&& collections::command_history_matches(intent.previous@, e.command, true)
        })
        &&& record_checks::runtime_custody_matches(e.phase, e.fence, e.pause, e.revive, e.grant, custody, true)
    }
}

pub open spec fn access_record_evidence_rule<A>(e: &RecordEvidence, decision: RequestDecision<A>, result: Result<Option<A>, ()>) -> bool {
    let (kind, accepted) = match decision {
        RequestDecision::Undecided => (DecisionKind::None, Ok(None)),
        RequestDecision::Approved(approval) => (DecisionKind::Approved, Ok(Some(approval))),
        RequestDecision::Denied => (DecisionKind::Denied, Ok(None)),
    };
    let valid = valid_record_evidence(e, kind);
    &&& (valid ==> result == accepted)
    &&& (!valid ==> result == Err(()))
}

pub open spec fn connection_byte(byte: u8) -> bool {
    65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57 || byte == 45 || byte == 95
}

pub open spec fn access_connection_id_rule(id: Seq<u8>, valid: bool) -> bool {
    valid <==> 1 <= id.len() <= 128
        && forall |index: int| 0 <= index < id.len() ==> connection_byte(#[trigger] id[index])
}

pub open spec fn access_connection_scope_rule(connection: Option<Connection>, services: Seq<&str>, sandbox: &str, scope: Option<u64>, binding: Option<(&str, u64)>, valid: bool) -> bool {
    let valid_scope = {
        &&& (connection.is_some() ==> {
            let selected = connection.unwrap();
            &&& (exists |index: int| 0 <= index < services.len()
                && services[index]@ == selected.service@)
            &&& access_connection_id_rule(selected.id@, true)
        })
        &&& record_checks::connection_binding_identity(sandbox, scope, connection.is_some(), binding, true)
    };
    &&& (valid_scope ==> valid)
    &&& (valid ==> valid_scope)
}

pub open spec fn approved_name_is_valid(service: &str) -> bool {
    access_connection_id_rule(vstd::utf8::encode_utf8(service@), true)
}

pub open spec fn approved_in_order(services: Seq<&str>, index: int) -> bool {
    collections::byte_order_matches(vstd::utf8::encode_utf8(services[index - 1]@),
        vstd::utf8::encode_utf8(services[index]@), true)
}

pub open spec fn access_approval_order_rule(services: Seq<&str>, valid: bool) -> bool {
    valid <==> forall |index: int| 1 <= index < services.len() ==> #[trigger] approved_in_order(services, index)
}

pub open spec fn access_approval_evidence_rule(approval: &Approval, proposed: Seq<&str>, approved: Seq<&str>, valid: bool) -> bool {
    let valid_approval = {
        &&& 1 <= approved.len() <= 32
        &&& forall |i: int| 0 <= i < approved.len() ==> #[trigger] approved_name_is_valid(approved[i])
        &&& approval.key_bytes == 64
        &&& owner_authority::owner_authority_matches(approval.policy, approval.grant, approval.replay, approval.authority@, true)
        &&& collections::approval_retains_proposed_services(proposed, approved, true)
        &&& access_approval_order_rule(approved, true)
    };
    &&& (valid_approval ==> valid)
    &&& (valid ==> valid_approval)
}

}
