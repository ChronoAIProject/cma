verus! {

pub ghost enum ActorEvidence {
    Human(Seq<char>),
    Api(Seq<char>, Option<Seq<char>>),
    Trigger(Seq<char>, Seq<char>),
    Channel(Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>),
}

pub open spec fn actor_evidence(actor: Option<&ResourceActor>) -> Option<ActorEvidence> {
    match actor {
        None => None,
        Some(ResourceActor::Human { subject }) => Some(ActorEvidence::Human(subject.0@)),
        Some(ResourceActor::Api { subject, delegation_id }) => Some(ActorEvidence::Api(subject.0@,
            match delegation_id { Some(id) => Some(id@), None => None },
        )),
        Some(ResourceActor::Trigger { subject, launch_id }) =>
            Some(ActorEvidence::Trigger(subject.0@, launch_id.0@)),
        Some(ResourceActor::Channel { bridge_id, grant_id, platform, chat_id, sender_id }) =>
            Some(ActorEvidence::Channel(bridge_id@, grant_id@, platform@, chat_id@, sender_id@)),
    }
}

pub open spec fn retained_actor_evidence(actor: &Option<ResourceActor>) -> Option<ActorEvidence> {
    match actor {
        Some(actor) => actor_evidence(Some(actor)),
        None => None,
    }
}

pub open spec fn exact_provenance_actor_rule(
    left: Option<&ResourceActor>, right: Option<&ResourceActor>, result: bool,
) -> bool {
    result == (actor_evidence(left) == actor_evidence(right))
}

pub ghost enum CreationEvidence {
    Manual,
    Trigger(Seq<char>, Seq<char>, Option<ActorEvidence>),
    ChannelBridge(Seq<char>, Seq<char>, u64, Seq<char>),
    LegacyUnknown,
}

pub open spec fn creation_evidence(value: &AgentCreationOrigin) -> CreationEvidence {
    match value {
        AgentCreationOrigin::Manual => CreationEvidence::Manual,
        AgentCreationOrigin::Trigger { trigger_id, launch_id, launching_actor } =>
            CreationEvidence::Trigger(trigger_id@, launch_id@, retained_actor_evidence(launching_actor)),
        AgentCreationOrigin::ChannelBridge { bridge_id, partition_id, generation, source_reference } =>
            CreationEvidence::ChannelBridge(bridge_id@, partition_id@, *generation, source_reference@),
        AgentCreationOrigin::LegacyUnknown => CreationEvidence::LegacyUnknown,
    }
}

pub open spec fn exact_creation_origin_rule(
    left: &AgentCreationOrigin, right: &AgentCreationOrigin, result: bool,
) -> bool {
    result == (creation_evidence(left) == creation_evidence(right))
}

pub ghost enum ProvisioningEvidence {
    Manual,
    Lifecycle(Seq<char>),
    WorkspaceProfile(u16),
    Trigger(Seq<char>, Seq<char>),
}

pub open spec fn provisioning_evidence(value: &AgentOrigin) -> ProvisioningEvidence {
    match value {
        AgentOrigin::Manual => ProvisioningEvidence::Manual,
        AgentOrigin::Lifecycle { operation_id } => ProvisioningEvidence::Lifecycle(operation_id@),
        AgentOrigin::WorkspaceProfile { index } => ProvisioningEvidence::WorkspaceProfile(*index),
        AgentOrigin::Trigger { trigger_id, launch_id } => ProvisioningEvidence::Trigger(trigger_id@, launch_id@),
    }
}

pub open spec fn exact_provisioning_origin_rule(left: &AgentOrigin, right: &AgentOrigin, result: bool) -> bool {
    result == (provisioning_evidence(left) == provisioning_evidence(right))
}

pub open spec fn owner_evidence(value: &ResourceOwner) -> (bool, Seq<char>) {
    match value {
        ResourceOwner::Person { subject } => (true, subject.0@),
        ResourceOwner::Organization { subject } => (false, subject.0@),
    }
}

pub open spec fn creation_identity(value: &AgentCreationProvenance) -> (
    u16, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>,
) {
    (value.schema_version, value.agent_id.0@, value.agent_created_at@,
        value.sandbox_id.0@, value.sandbox_created_at@, value.workspace_id.0@,
        value.worktree_id.0@, value.creation_fingerprint@)
}

pub open spec fn exact_agent_creation_provenance_rule(
    left: &AgentCreationProvenance, right: &AgentCreationProvenance, result: bool,
) -> bool {
    result == (creation_identity(left) == creation_identity(right)
        && owner_evidence(&left.owner) == owner_evidence(&right.owner)
        && creation_evidence(&left.creation_origin) == creation_evidence(&right.creation_origin)
        && retained_actor_evidence(&left.created_by) == retained_actor_evidence(&right.created_by)
        && provisioning_evidence(&left.provisioning_origin) == provisioning_evidence(&right.provisioning_origin))
}

}
