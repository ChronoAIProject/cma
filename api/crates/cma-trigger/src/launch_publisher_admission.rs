//! New Agent effects read publisher erasure fences after durable replay.

use cma_kit_mongo::majority_collection;
use layer2_core::profiles::{PermissionLevel, SkillRef, SkillSource, ThinkingEffort};
use layer2_core::trigger_domain::{
    AgentReusePolicy, ButtonLabel, Launch, Presentation, ReusePolicy, SandboxReusePolicy, Theme,
    TriggerConsent, TriggerContent, TriggerImage, TriggerInlineAgent, TriggerInlineTarget,
    TriggerInlineWorkspace, TriggerQuickMessage, TriggerRepository, TriggerRevision, TriggerTarget,
    WorkspaceReusePolicy,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};

use crate::launch_publisher_admission_rules::{
    publisher_admission_authority, publisher_admission_definition,
    publisher_admission_revision_index, PublisherRevisionField, PublisherRevisionView,
};
use crate::trigger_definition_documents::{read_revision, read_trigger, revision_key};

pub const TRIGGER_DEFINITIONS: &str = "trigger_definitions";
pub const TRIGGER_DEFINITION_REVISIONS: &str = "trigger_definition_revisions";

/// Existing admissions replay before reaching this fence. A retained anonymous
/// Profile can support an existing Agent, but cannot authorize a new effect for
/// a publisher whose definition or exact revision has been erased.
// formal: core — Require the surviving immutable publisher authority for a fresh Agent. | launch_publisher_admission_rules::publisher_admission_authority
pub async fn fence_new_agent_publisher(
    db: &Database,
    launch: &Launch,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    Ok(surviving_launch_revision(db, launch, session)
        .await?
        .is_some())
}

// formal: blocked — MongoDB ClientSession and BSON decoding read the two unfenced records in order | blocked | publisher_admission_definition, publisher_admission_revision_index and publisher_admission_authority | launch_publisher_admission_requires_the_latest_exact_live_revision
pub async fn surviving_launch_revision(
    db: &Database,
    launch: &Launch,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<TriggerRevision>> {
    let definitions = majority_collection::<Document>(db, TRIGGER_DEFINITIONS);
    let Some(definition) = definitions
        .find_one(doc! {
            "_id": launch.trigger_id.as_str(),
            "account_erasure_fenced": { "$ne": true },
        })
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let Ok(stored) = read_trigger(&definition) else {
        return Ok(None);
    };
    let trigger = &stored.trigger;
    let trigger_id = launch.trigger_id.as_str();
    let public_id = launch.public_id.as_str();
    if !publisher_admission_definition(
        trigger_id,
        public_id,
        trigger.id.as_str(),
        trigger.public_id.as_ref().map(|id| id.as_str()),
    ) {
        return Ok(None);
    }
    let digests: Vec<_> = trigger
        .revisions
        .iter()
        .map(|revision| revision.digest.as_str())
        .collect();
    let Some(index) = publisher_admission_revision_index(&digests, &launch.revision_digest) else {
        return Ok(None);
    };
    let expected = &trigger.revisions[index];
    let revisions = majority_collection::<Document>(db, TRIGGER_DEFINITION_REVISIONS);
    let Some(revision) = revisions
        .find_one(doc! {
            "_id": revision_key(trigger_id, expected.revision),
            "account_erasure_fenced": { "$ne": true },
        })
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let Ok(published) = read_revision(&revision) else {
        return Ok(None);
    };
    if !publisher_admission_authority(
        &revision_view(trigger_id, public_id, trigger.owner.as_str(), expected),
        &revision_view(
            &published.trigger_id,
            published.public_id.as_str(),
            &published.owner,
            &published.revision,
        ),
    ) {
        return Ok(None);
    }
    // Erasure commits these fences and waits for older transactions before
    // discovering references. Ordinary pause/retirement still permits accepted
    // Launch continuation, without creating catalogue write contention.
    Ok(Some(published.revision))
}

// formal: no decision — Borrow the complete typed revision and its original envelope identity.
fn revision_view<'a>(
    trigger: &'a str,
    public: &'a str,
    owner: &'a str,
    revision: &'a TriggerRevision,
) -> PublisherRevisionView<'a> {
    let TriggerRevision {
        revision,
        content,
        digest,
        published_at,
        publisher_deleted,
    } = revision;
    PublisherRevisionView {
        trigger,
        public,
        owner,
        revision: *revision,
        digest,
        published_at,
        publisher_deleted: *publisher_deleted,
        content: content_fields(content),
    }
}

// formal: no decision — Project every content field and enum variant in order, retaining original text.
fn content_fields(content: &TriggerContent) -> Vec<PublisherRevisionField<'_>> {
    use PublisherRevisionField::{Absent, Flag, Number, Text};

    let TriggerContent {
        presentation,
        target,
        reuse,
        first_message,
        quick_messages,
        consent,
    } = content;
    let Presentation {
        title,
        description,
        button_label,
        theme,
        signup_hint,
    } = presentation;
    let TriggerTarget {
        sandbox_profile,
        workspace_profile,
        agent_profile,
        inline,
    } = target;
    let ReusePolicy {
        sandbox,
        workspace,
        agent,
    } = reuse;
    let TriggerConsent { always_review } = consent;

    let mut fields = vec![
        Text(title),
        Text(description),
        Number(match button_label {
            ButtonLabel::OpenInCma => 0,
            ButtonLabel::ChatWithThis => 1,
            ButtonLabel::RunWithCma => 2,
            ButtonLabel::TryIt => 3,
        }),
        Number(match theme {
            Theme::Auto => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        }),
        signup_hint.as_deref().map_or(Absent, Text),
        Text(sandbox_profile.id.as_str()),
        Number(u64::from(sandbox_profile.revision)),
        Text(workspace_profile.id.as_str()),
        Number(u64::from(workspace_profile.revision)),
        Text(agent_profile.id.as_str()),
        Number(u64::from(agent_profile.revision)),
        Number(match sandbox {
            SandboxReusePolicy::ReuseExisting => 0,
            SandboxReusePolicy::AlwaysNew => 1,
        }),
        Number(match workspace {
            WorkspaceReusePolicy::ReuseExisting => 0,
            WorkspaceReusePolicy::AlwaysNew => 1,
        }),
        Number(match agent {
            AgentReusePolicy::ResumeExisting => 0,
            AgentReusePolicy::AlwaysNew => 1,
            AgentReusePolicy::Ask => 2,
        }),
        Text(first_message),
        Flag(*always_review),
        Number(quick_messages.len() as u64),
    ];
    for TriggerQuickMessage {
        name,
        description,
        text,
    } in quick_messages
    {
        fields.extend([Text(name), Text(description), Text(text)]);
    }

    fields.push(Flag(inline.is_some()));
    if let Some(TriggerInlineTarget {
        machine_included,
        image,
        agent,
        workspace,
    }) = inline
    {
        fields.extend([Flag(*machine_included), Flag(image.is_some())]);
        if let Some(TriggerImage {
            id,
            version,
            reference,
        }) = image
        {
            fields.extend([
                Text(id),
                version.as_deref().map_or(Absent, Text),
                reference.as_deref().map_or(Absent, Text),
            ]);
        }
        let TriggerInlineAgent {
            model,
            reasoning_effort,
            permission_mode,
            skills,
            system_prompt,
            services,
        } = agent;
        fields.extend([
            model.as_deref().map_or(Absent, Text),
            Number(match reasoning_effort {
                ThinkingEffort::Minimal => 0,
                ThinkingEffort::Low => 1,
                ThinkingEffort::Medium => 2,
                ThinkingEffort::High => 3,
                ThinkingEffort::XHigh => 4,
            }),
            Number(match permission_mode {
                PermissionLevel::Guarded => 0,
                PermissionLevel::Autonomous => 1,
            }),
            Text(system_prompt),
            Number(skills.len() as u64),
        ]);
        for SkillRef {
            source,
            id,
            version,
        } in skills
        {
            fields.extend([
                Number(match source {
                    SkillSource::Ornn => 0,
                }),
                Text(id.as_str()),
                version.as_deref().map_or(Absent, Text),
            ]);
        }
        fields.push(Number(services.len() as u64));
        fields.extend(services.iter().map(|service| Text(service.as_str())));
        fields.push(Flag(workspace.is_some()));
        if let Some(TriggerInlineWorkspace { repository }) = workspace {
            fields.push(Flag(repository.is_some()));
            if let Some(TriggerRepository { url, reference }) = repository {
                fields.extend([Text(url), reference.as_deref().map_or(Absent, Text)]);
            }
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::ids::{ServiceId, SkillId};
    use layer2_core::trigger_domain::test_support::{content, seed_profiles, Visibilities};

    #[tokio::test]
    async fn publisher_projection_keeps_optional_and_ordered_revision_content() {
        let seed = seed_profiles(Visibilities::default(), true).await;
        let mut original =
            TriggerRevision::new(3, content(seed.target), "2026-12-31T00:00:00Z".into()).unwrap();
        original.content.quick_messages = vec![
            TriggerQuickMessage {
                name: "one".into(),
                description: "first".into(),
                text: "1".into(),
            },
            TriggerQuickMessage {
                name: "two".into(),
                description: "second".into(),
                text: "2".into(),
            },
        ];
        original.content.target.inline = Some(TriggerInlineTarget {
            machine_included: false,
            image: Some(TriggerImage {
                id: "image".into(),
                version: None,
                reference: None,
            }),
            agent: TriggerInlineAgent {
                model: None,
                reasoning_effort: ThinkingEffort::Medium,
                permission_mode: PermissionLevel::Guarded,
                skills: vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("proof"),
                    version: None,
                }],
                system_prompt: "original".into(),
                services: vec![ServiceId::new("github"), ServiceId::new("drive")],
            },
            workspace: Some(TriggerInlineWorkspace { repository: None }),
        });

        let expected = revision_view("trigger", "public", "owner", &original);
        let same = original.clone();
        assert!(publisher_admission_authority(
            &expected,
            &revision_view("trigger", "public", "owner", &same)
        ));

        let changes: [fn(&mut TriggerContent); 7] = [
            |content| content.presentation.theme = Theme::Light,
            |content| content.quick_messages.swap(0, 1),
            |content| {
                content
                    .target
                    .inline
                    .as_mut()
                    .unwrap()
                    .agent
                    .system_prompt
                    .push('!')
            },
            |content| {
                content
                    .target
                    .inline
                    .as_mut()
                    .unwrap()
                    .agent
                    .services
                    .swap(0, 1)
            },
            |content| {
                content.target.inline.as_mut().unwrap().agent.skills[0].version =
                    Some(String::new())
            },
            |content| {
                content
                    .target
                    .inline
                    .as_mut()
                    .unwrap()
                    .image
                    .as_mut()
                    .unwrap()
                    .reference = Some(String::new())
            },
            |content| content.target.inline.as_mut().unwrap().workspace = None,
        ];
        for change in changes {
            let mut candidate = original.clone();
            change(&mut candidate.content);
            assert_ne!(candidate, original);
            assert!(!publisher_admission_authority(
                &expected,
                &revision_view("trigger", "public", "owner", &candidate)
            ));
        }
    }
}
