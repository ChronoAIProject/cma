verus! {

pub open spec fn control_receipt_window_rule<R, Timeout>(
    credential_left: Option<u128>,
    read_left: u128,
    read: &Result<R, Timeout>,
    answer: &ControlReceiptWindow<R>,
) -> bool {
    match answer {
        ControlReceiptWindow::CredentialExpired => credential_left == Some(0u128),
        ControlReceiptWindow::DeadlineElapsed =>
            credential_left != Some(0u128) && (read_left == 0 || read is Err),
        ControlReceiptWindow::InTime(value) =>
            credential_left != Some(0u128) && read_left > 0 && (read matches Ok(original) && value == original),
    }
}

pub open spec fn control_receipt_command_rule(command: AgentOperationKind, allowed: bool) -> bool {
    allowed <==> command is Interrupt
}

pub open spec fn control_receipt_credential_rule<Time>(
    principal_valid: bool,
    actor: &ResourceActor,
    credential: &CredentialSource<Time>,
    plan: ControlReceiptCredential,
) -> bool {
    let ordinary = cma_types::resource_access::ordinary_subject_spec(actor) is Some;
    let unbound = credential is Binding || credential is IdentityProxy || credential is RequestBoundRead;
    let admitted = principal_valid && ordinary && !unbound;
    match plan {
        ControlReceiptCredential::Refused => !admitted,
        ControlReceiptCredential::ResourceFirst => admitted && credential is Independent,
        ControlReceiptCredential::AuthorityFirst => admitted && !(credential is Independent),
    }
}


pub open spec fn control_receipt_key_rule(
    stored: &ControlReceiptKey<'_>,
    request: &ControlReceiptKey<'_>,
    same: bool,
) -> bool {
    same <==> stored.scope@ == request.scope@ && stored.digest@ == request.digest@
}

pub open spec fn control_receipt_actor_key(actor: &ResourceActor) -> (
    nat, Seq<char>, Option<Seq<char>>, Option<Seq<char>>, Option<Seq<char>>, Option<Seq<char>>,
) {
    match actor {
        ResourceActor::Human { subject } => (0, subject.0@, None, None, None, None),
        ResourceActor::Api { subject, delegation_id } =>
            (1, subject.0@, control_receipt_replay_principal(delegation_id), None, None, None),
        ResourceActor::Trigger { subject, launch_id } =>
            (2, subject.0@, Some(launch_id.0@), None, None, None),
        ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id } =>
            (3, bridge_id@, Some(grant_id@), Some(platform@), Some(chat_id@), Some(sender_id@)),
    }
}

pub open spec fn control_receipt_identity_rule(
    stored: &ControlReceiptIdentity<'_>,
    request: &ControlReceiptIdentity<'_>,
    same: bool,
) -> bool {
    same <==> crate::command_status_rules::command_status_owner_rule(stored.owner, request.owner, true)
        && control_receipt_actor_key(stored.actor) == control_receipt_actor_key(request.actor)
        && stored.agent@ == request.agent@
        && stored.created@ == request.created@
}

pub open spec fn control_receipt_authority_rule(
    stored: &AgentAuthorizationRevision,
    current: &AgentAuthorizationRevision,
    same: bool,
) -> bool {
    same <==> stored.authority_id@ == current.authority_id@
        && stored.policy_revision == current.policy_revision
        && stored.grant_revision == current.grant_revision
        && control_receipt_replay_principal(&stored.replay_principal)
            == control_receipt_replay_principal(&current.replay_principal)
}

pub open spec fn control_receipt_replay_principal(principal: &Option<String>) -> Option<Seq<char>> {
    match principal {
        Some(principal) => Some(principal@),
        None => None,
    }
}

}
