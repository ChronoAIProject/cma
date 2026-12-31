//! Receiver replacement and absence verification for suspended or retired Sandboxes.
use super::{
    model_pod_binding::PodBinding,
    runtime_stream_receiver_policy::{
        receiver_captured_identity, receiver_member_observation,
        receiver_needs_second_absence, receiver_transition_generation, ReceiverTransition,
    },
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use std::future::Future;

pub struct ReceiverSubject<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub captured: &'a PodBinding,
}

impl ReceiverSubject<'_> {
    // formal: core — Match the carried subject to the original captured Pod and generation. | agent_sandbox::runtime_stream_receiver_policy::receiver_captured_identity
    fn matches(&self, transition: ReceiverTransition) -> bool {
        receiver_captured_identity(
            self.name,
            self.uid,
            &self.captured.sandbox_name,
            &self.captured.sandbox_uid,
            &self.captured.pod_uid,
        ) && receiver_transition_generation(
            transition,
            self.captured.runtime_generation,
            self.generation,
        )
    }

    // formal: blocked — Use the original member projection for the selected transition. | Kubernetes dynamic metadata and JSON | Keep the exact annotations, literal mode and canonical generation. | receiver_subject_rule_distinguishes_transition_generations
    fn observes(
        &self,
        transition: ReceiverTransition,
        member: &DynamicObject,
        ready: bool,
    ) -> bool {
        receiver_member_observation(
            transition,
            &member.name_any(),
            self.name,
            member.metadata.deletion_timestamp.is_some(),
            ready,
            member
                .data
                .pointer("/spec/operatingMode")
                .and_then(|v| v.as_str()),
            member.annotations().get("cma/sandbox").map(String::as_str),
            self.sandbox_id,
            member
                .annotations()
                .get("cma/runtime-generation")
                .map(String::as_str),
            &self.generation.to_string(),
        )
    }
}

// formal: blocked — Require the original successor and exact predecessor absence before binding. | Kubernetes named reads and original ownership callbacks | Preserve the admission check and both member reads, and reread any differently named predecessor only after the successor is owned. | revived_receiver_requires_absent_predecessor_and_one_owned_successor
pub async fn observe_replacement_receiver<E, Read, Successor, Absence>(
    subject: ReceiverSubject<'_>,
    read: impl Fn() -> Read,
    successor: impl FnOnce() -> Successor,
    predecessor_absent: impl FnOnce() -> Absence,
    ready: impl FnOnce(&DynamicObject) -> bool,
    owned_pod: impl FnOnce(&Pod) -> bool,
    bind: impl FnOnce(&DynamicObject, &Pod) -> Result<PodBinding, E>,
    rejected: impl FnOnce(&str) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<PodBinding, E>
where
    Read: Future<Output = Result<Option<DynamicObject>, E>>,
    Successor: Future<Output = Result<Pod, E>>,
    Absence: Future<Output = Result<Option<String>, E>>,
{
    let unresolved = || unavailable("Replacement predecessor receiver absence is unconfirmed");
    if !subject.matches(ReceiverTransition::Replacement) {
        return Err(rejected(
            "Replacement predecessor differs from the captured receiver",
        ));
    }
    let member = read().await?.ok_or_else(unresolved)?;
    if !subject.observes(ReceiverTransition::Replacement, &member, ready(&member)) {
        return Err(unresolved());
    }
    let pod = successor().await?;
    if !owned_pod(&pod)
        || (receiver_needs_second_absence(subject.name, &subject.captured.pod_name)
            && predecessor_absent().await?.is_none())
    {
        return Err(unresolved());
    }
    let binding = bind(&member, &pod)?;
    let after = read().await?.ok_or_else(unresolved)?;
    if after != member {
        return Err(unresolved());
    }
    Ok(binding)
}

// formal: blocked — Require the same suspended member and actual absence for the named Pods. | Kubernetes named reads and original absence callback | Stop on the first missing witness and compare the second member snapshot and version. | paused_receiver_requires_complete_absence_of_captured_and_member_pods
pub async fn verify_paused_receiver_absent<'a, E, Read, Absence>(
    subject: ReceiverSubject<'a>,
    read: impl Fn() -> Read,
    absent_pod: impl Fn(&'a str) -> Absence,
    rejected: impl FnOnce(&str) -> E,
    unavailable: impl Fn(&str) -> E,
) -> Result<(), E>
where
    Read: Future<Output = Result<Option<DynamicObject>, E>>,
    Absence: Future<Output = Result<Option<String>, E>>,
{
    if !subject.matches(ReceiverTransition::Pause) {
        return Err(rejected("Pause binding differs from the captured receiver"));
    }
    let absent = || unavailable("Suspended Sandbox receiver absence is unconfirmed");
    let before = read().await?.ok_or_else(absent)?;
    if !subject.observes(ReceiverTransition::Pause, &before, false) {
        return Err(absent());
    }
    if absent_pod(subject.name).await?.is_none()
        || (receiver_needs_second_absence(subject.name, &subject.captured.pod_name)
            && absent_pod(&subject.captured.pod_name).await?.is_none())
    {
        return Err(absent());
    }
    let after = read().await?.ok_or_else(absent)?;
    if before.resource_version() != after.resource_version() || before != after {
        return Err(absent());
    }
    Ok(())
}
