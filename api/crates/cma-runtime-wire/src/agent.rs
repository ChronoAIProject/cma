#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::byte_sink::{
    append_u64, bytes_field_u64, digest_hex, digest_matches, field_u64, optional_field_u64,
    ByteSink,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[cfg(verus_keep_ghost)]
include!("agent_spec.rs");
/// Stable slot identity. It is always the owning agent's identifier.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentSlot(pub String);

impl Serialize for AgentSlot {
    // formal: core — Serialize the complete transparent slot text. | serde | The core proves the text and Serde supplies its encoding. | agent::AgentSlot::as_str
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AgentSlot {
    // formal: blocked — Decode the retained transparent slot string. | serde | Serde owns the string decoder. | serde_diagnostics::retained_agent_slot_and_skill_keep_literal_bytes
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

impl AgentSlot {
    // formal: blocked — Store the complete supplied slot string. | conversion | The generic Into implementation supplies the string. | serde_diagnostics::retained_agent_slot_and_skill_keep_literal_bytes
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // Rule — Borrow the complete slot text without changing its spelling.
    #[cfg_attr(verus_keep_ghost, verus_spec(text => ensures agent_slot_text(self, text)))]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Model reasoning setting supported by the agent profile.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ReasoningEffort {
    Minimal,
    Low,
    #[default]
    Medium,
    High,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "xhigh"))]
    XHigh,
}

impl ReasoningEffort {
    // Rule — Emit the stable text used by this reasoning effort in request identities.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reasoning_label_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }
}

/// Alias matching the profile-layer name without coupling the two layers.
pub type ThinkingEffort = ReasoningEffort;

/// Authority granted to an agent inside the outer sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum PermissionLevel {
    #[default]
    Guarded,
    Autonomous,
}

/// Runtime choices carried on every agent open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RuntimeOptions {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub model: Option<String>,
    pub reasoning_effort: ReasoningEffort,
    pub permission: PermissionLevel,
    pub own_credential: bool,
    /// Put the complete provider process behind an independent filesystem,
    /// process and network boundary. This requires the pinned runtime's bwrap.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub isolated_agent: bool,
    pub working_directory: String,
    pub home_directory: String,
    pub slot: AgentSlot,
}

/// One requested skill archive fetched by the runtime supervisor. The source
/// URL is a replaceable locator; the archive digest is the content identity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkill {
    pub id: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub archive_sha256: String,
    pub source_url: String,
}

#[derive(Deserialize)]
#[serde(rename = "AgentSkill", deny_unknown_fields)]
struct AgentSkillEncoding {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub archive_sha256: String,
    pub source_url: String,
}

#[derive(Serialize)]
#[serde(rename = "AgentSkill", deny_unknown_fields)]
struct AgentSkillEncodingRef<'a> {
    pub id: &'a String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: &'a Option<String>,
    pub archive_sha256: &'a String,
    pub source_url: &'a String,
}

impl Serialize for AgentSkill {
    // formal: blocked — Emit the retained skill fields in wire order. | serde | The generated serializer owns the field names and omits absent optional fields. | serde_diagnostics::retained_agent_slot_and_skill_keep_literal_bytes
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AgentSkillEncodingRef {
            id: &self.id,
            name: &self.name,
            version: &self.version,
            archive_sha256: &self.archive_sha256,
            source_url: &self.source_url,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AgentSkill {
    // formal: blocked — Decode the retained skill and optional fields. | serde | Serde owns field selection, default handling and typed JSON refusals. | serde_diagnostics::retained_agent_and_ledger_decoders_keep_exact_refusals
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = AgentSkillEncoding::deserialize(deserializer)?;
        Ok(Self {
            id: value.id,
            name: value.name,
            version: value.version,
            archive_sha256: value.archive_sha256,
            source_url: value.source_url,
        })
    }
}

/// Agent-profile material to render into a provider-specific home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentHomeRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub options: RuntimeOptions,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub system_prompt: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub skills: Vec<AgentSkill>,
}

impl AgentHomeRequest {
    // formal: core — Construct the request and attach its computed digest. | sha2 | The arguments are converted before the checked field projection and the digest is supplied by sha2. | agent::AgentHomeRequest::from_fields
    pub fn new(
        operation_id: impl Into<String>,
        options: RuntimeOptions,
        system_prompt: impl Into<String>,
        skills: Vec<AgentSkill>,
    ) -> Self {
        let mut request =
            Self::from_fields(operation_id.into(), options, system_prompt.into(), skills);
        request.request_sha256 = request.computed_sha256();
        request
    }

    // Rule — Preserve the input fields and initialize an empty digest before hashing.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures agent_home_construction(&result, &operation_id, &options, &system_prompt, &skills),
    ))]
    pub fn from_fields(
        operation_id: String,
        options: RuntimeOptions,
        system_prompt: String,
        skills: Vec<AgentSkill>,
    ) -> Self {
        Self {
            operation_id,
            request_sha256: String::new(),
            options,
            system_prompt,
            skills,
        }
    }

    // Rule — Frame the retained options, prompt and skill declarations.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures agent_home_bytes_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_input(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.home.request.v1\0".as_bytes());
        options_field(sink, &self.options);
        field_u64(sink, self.system_prompt.as_str());
        skills_field(sink, &self.skills);
    }

    // formal: core — Encode the covered request bytes and return their lowercase digest. | sha2 | The streaming encoder owns the byte sequence and sha2 owns the hash. | agent::AgentHomeRequest::write_sha256_input
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_input(&mut digest);
        digest_hex(&digest.finalize().into())
    }

    // formal: core — Compare the stored digest with the computed digest. | sha2 | Compute the library digest before the exact validated text comparison. | byte_sink::digest_matches
    pub fn has_valid_sha256(&self) -> bool {
        digest_matches(&self.request_sha256, &self.computed_sha256())
    }
}

/// Open one agent after its home and worktree exist.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentOpenRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub options: RuntimeOptions,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub resume_conversation: Option<String>,
}

impl AgentOpenRequest {
    // formal: core — Construct the request and attach its computed digest. | sha2 | The arguments are converted before the checked field projection and the digest is supplied by sha2. | agent::AgentOpenRequest::from_fields
    pub fn new(
        operation_id: impl Into<String>,
        options: RuntimeOptions,
        resume_conversation: Option<String>,
    ) -> Self {
        let mut request = Self::from_fields(operation_id.into(), options, resume_conversation);
        request.request_sha256 = request.computed_sha256();
        request
    }

    // Rule — Preserve the input fields and initialize an empty digest before hashing.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures agent_open_construction(&result, &operation_id, &options, &resume_conversation),
    ))]
    pub fn from_fields(
        operation_id: String,
        options: RuntimeOptions,
        resume_conversation: Option<String>,
    ) -> Self {
        Self {
            operation_id,
            request_sha256: String::new(),
            options,
            resume_conversation,
        }
    }

    // Rule — Frame the retained options and optional resumed conversation.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures agent_open_bytes_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_input(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.open.request.v1\0".as_bytes());
        options_field(sink, &self.options);
        let conversation = match &self.resume_conversation {
            Some(value) => Some(value.as_str()),
            None => None,
        };
        optional_field_u64(sink, conversation);
    }

    // formal: core — Encode the covered request bytes and return their lowercase digest. | sha2 | The streaming encoder owns the byte sequence and sha2 owns the hash. | agent::AgentOpenRequest::write_sha256_input
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_input(&mut digest);
        digest_hex(&digest.finalize().into())
    }

    // formal: core — Compare the stored digest with the computed digest. | sha2 | Compute the library digest before the exact validated text comparison. | byte_sink::digest_matches
    pub fn has_valid_sha256(&self) -> bool {
        digest_matches(&self.request_sha256, &self.computed_sha256())
    }
}

/// Stop one agent process while retaining its durable home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentCloseRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
}

impl AgentCloseRequest {
    // formal: core — Construct the request and attach its computed digest. | sha2 | The arguments are converted before the checked field projection and the digest is supplied by sha2. | agent::AgentCloseRequest::from_fields
    pub fn new(operation_id: impl Into<String>, agent_id: AgentSlot) -> Self {
        let mut request = Self::from_fields(operation_id.into(), agent_id);
        request.request_sha256 = request.computed_sha256();
        request
    }

    // Rule — Preserve the input fields and initialize an empty digest before hashing.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures agent_close_construction(&result, &operation_id, &agent_id),
    ))]
    pub fn from_fields(operation_id: String, agent_id: AgentSlot) -> Self {
        Self {
            operation_id,
            request_sha256: String::new(),
            agent_id,
        }
    }

    // Rule — Frame the exact Agent slot under the operation domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures agent_close_bytes_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_input(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.close.request.v1\0".as_bytes());
        field_u64(sink, self.agent_id.0.as_str());
    }

    // formal: core — Encode the covered request bytes and return their lowercase digest. | sha2 | The streaming encoder owns the byte sequence and sha2 owns the hash. | agent::AgentCloseRequest::write_sha256_input
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_input(&mut digest);
        digest_hex(&digest.finalize().into())
    }

    // formal: core — Compare the stored digest with the computed digest. | sha2 | Compute the library digest before the exact validated text comparison. | byte_sink::digest_matches
    pub fn has_valid_sha256(&self) -> bool {
        digest_matches(&self.request_sha256, &self.computed_sha256())
    }
}

/// Remove one stopped agent's durable home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentHomeRemoveRequest {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
}

impl AgentHomeRemoveRequest {
    // formal: core — Construct the request and attach its computed digest. | sha2 | The arguments are converted before the checked field projection and the digest is supplied by sha2. | agent::AgentHomeRemoveRequest::from_fields
    pub fn new(operation_id: impl Into<String>, agent_id: AgentSlot) -> Self {
        let mut request = Self::from_fields(operation_id.into(), agent_id);
        request.request_sha256 = request.computed_sha256();
        request
    }

    // Rule — Preserve the input fields and initialize an empty digest before hashing.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures agent_remove_construction(&result, &operation_id, &agent_id),
    ))]
    pub fn from_fields(operation_id: String, agent_id: AgentSlot) -> Self {
        Self {
            operation_id,
            request_sha256: String::new(),
            agent_id,
        }
    }

    // Rule — Frame the exact Agent slot under the operation domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures agent_remove_bytes_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_input(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.home.remove.request.v1\0".as_bytes());
        field_u64(sink, self.agent_id.0.as_str());
    }

    // formal: core — Encode the covered request bytes and return their lowercase digest. | sha2 | The streaming encoder owns the byte sequence and sha2 owns the hash. | agent::AgentHomeRemoveRequest::write_sha256_input
    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_input(&mut digest);
        digest_hex(&digest.finalize().into())
    }

    // formal: core — Compare the stored digest with the computed digest. | sha2 | Compute the library digest before the exact validated text comparison. | byte_sink::digest_matches
    pub fn has_valid_sha256(&self) -> bool {
        digest_matches(&self.request_sha256, &self.computed_sha256())
    }
}

/// One relative file materialized beneath an agent home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// One relative link materialized beneath an agent home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeSymlink {
    pub path: String,
    pub target: String,
}

/// Provider-specific home plan transported without interpreting its contents.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentHomePlan {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub files: Vec<HomeFile>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub symlinks: Vec<HomeSymlink>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub skills: Vec<AgentSkill>,
}

/// Exact process launch for one agent slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentLaunch {
    pub operation_id: String,
    pub request_sha256: String,
    pub agent_id: AgentSlot,
    pub cwd: String,
    pub home: String,
    pub program: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub args: Vec<String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub env: BTreeMap<String, String>,
}

impl AgentHomePlan {
    // Rule — Frame every file and link in retained order, including the original file bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures agent_plan_bytes_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_input(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.home.plan.v1\0".as_bytes());
        field_u64(sink, self.agent_id.0.as_str());
        let files = self.files.as_slice();
        append_u64(sink, files.len() as u64);
        let mut i = 0;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost start = sink.written(); }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant i <= files@.len(),
                sink.written() =~= start + file_entries(files@.take(i as int)),
            decreases files@.len() - i,
        ))]
        while i < files.len() {
            field_u64(sink, files[i].path.as_str());
            bytes_field_u64(sink, files[i].bytes.as_slice());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(file_entries, 2);
                assert(files@.take(i as int + 1).drop_last() =~= files@.take(i as int));
            }
            i += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(files@.take(i as int) =~= self.files@);
        }
        let links = self.symlinks.as_slice();
        append_u64(sink, links.len() as u64);
        let mut i = 0;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost start_links = sink.written(); }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant i <= links@.len(),
                sink.written() =~= start_links + link_entries(links@.take(i as int)),
            decreases links@.len() - i,
        ))]
        while i < links.len() {
            field_u64(sink, links[i].path.as_str());
            field_u64(sink, links[i].target.as_str());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(link_entries, 2);
                assert(links@.take(i as int + 1).drop_last() =~= links@.take(i as int));
            }
            i += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(links@.take(i as int) =~= self.symlinks@);
        }
        skills_field(sink, &self.skills);
    }

    // formal: core — Stream the retained materialization bytes and digest them. | sha2 | The encoder provides file and link framing and sha2 provides the hash. | agent::AgentHomePlan::write_sha256_input
    pub fn payload_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_input(&mut digest);
        digest_hex(&digest.finalize().into())
    }
}

impl AgentLaunch {
    // Rule — Frame the launch domain, slot, directories, command and ordered arguments.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures launch_prefix_rule(old(sink).written(), final(sink).written(), self),
    ))]
    pub fn write_sha256_prefix(&self, sink: &mut impl ByteSink) {
        sink.append("chrono.agent.launch.v1\0".as_bytes());
        field_u64(sink, self.agent_id.0.as_str());
        field_u64(sink, self.cwd.as_str());
        field_u64(sink, self.home.as_str());
        field_u64(sink, self.program.as_str());
        let args = self.args.as_slice();
        append_u64(sink, args.len() as u64);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost start = sink.written(); }
        let mut i = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant i <= args@.len(),
                sink.written() =~= start + argument_entries(args@.take(i as int)),
            decreases args@.len() - i,
        ))]
        while i < args.len() {
            field_u64(sink, args[i].as_str());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(argument_entries, 2);
                assert(args@.take(i as int + 1).drop_last() =~= args@.take(i as int));
            }
            i += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(args@.take(i as int) =~= self.args@);
        }
    }

    // formal: core — Stream the launch prefix and its sorted environment and digest those bytes. | BTreeMap and sha2 | The standard map supplies ordered entries and sha2 supplies the hash. | agent::AgentLaunch::write_sha256_prefix
    pub fn payload_sha256(&self) -> String {
        let mut digest = Sha256::new();
        self.write_sha256_prefix(&mut digest);
        append_u64(&mut digest, self.env.len() as u64);
        for (name, value) in &self.env {
            field_u64(&mut digest, name);
            field_u64(&mut digest, value);
        }
        digest_hex(&digest.finalize().into())
    }
}

// Rule — Append the runtime options in their retained order and append the isolation tag only when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures options_field_rule(old(sink).written(), final(sink).written(), options),
))]
pub fn options_field(sink: &mut impl ByteSink, options: &RuntimeOptions) {
    let model = match &options.model {
        Some(model) => Some(model.as_str()),
        None => None,
    };
    optional_field_u64(sink, model);
    field_u64(sink, options.reasoning_effort.as_str());
    field_u64(
        sink,
        match options.permission {
            PermissionLevel::Guarded => "guarded",
            PermissionLevel::Autonomous => "autonomous",
        },
    );
    sink.append(if options.own_credential { &[1] } else { &[0] });
    field_u64(sink, options.working_directory.as_str());
    field_u64(sink, options.home_directory.as_str());
    field_u64(sink, options.slot.0.as_str());
    if options.isolated_agent {
        field_u64(sink, "isolated-agent-v1");
    }
}

// Rule — Frame skill IDs, optional versions and digests, and add the names table only when any name exists.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures skills_field_rule(old(sink).written(), final(sink).written(), skills@),
))]
pub fn skills_field(sink: &mut impl ByteSink, skills: &[AgentSkill]) {
    append_u64(sink, skills.len() as u64);
    let mut i = 0;
    let mut has_name = false;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost start = sink.written(); }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= skills@.len(),
            sink.written() =~= start + unnamed_skills(skills@.take(i as int)),
            has_name == (exists |j: int| 0 <= j < i && #[trigger] skills@[j].name.is_some()),
        decreases skills@.len() - i,
    ))]
    while i < skills.len() {
        let skill = &skills[i];
        field_u64(sink, skill.id.as_str());
        let version = match &skill.version {
            Some(value) => Some(value.as_str()),
            None => None,
        };
        optional_field_u64(sink, version);
        field_u64(sink, skill.archive_sha256.as_str());
        has_name = has_name || skill.name.is_some();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(unnamed_skills, 2);
            assert(skills@.take(i as int + 1).drop_last() =~= skills@.take(i as int));
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(skills@.take(i as int) =~= skills@);
        assert(sink.written() =~= old(sink).written() + be_u64(skills@.len() as u64)
            + unnamed_skills(skills@));
    }
    if has_name {
        field_u64(sink, "skill-names-v1");
        append_u64(sink, skills.len() as u64);
        let mut i = 0;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost start_names = sink.written(); }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant i <= skills@.len(),
                sink.written() =~= start_names + skill_names(skills@.take(i as int)),
            decreases skills@.len() - i,
        ))]
        while i < skills.len() {
            let name = match &skills[i].name {
                Some(value) => Some(value.as_str()),
                None => None,
            };
            optional_field_u64(sink, name);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                reveal_with_fuel(skill_names, 2);
                assert(skills@.take(i as int + 1).drop_last() =~= skills@.take(i as int));
            }
            i += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(skills@.take(i as int) =~= skills@);
            assert(sink.written() =~= start_names + skill_names(skills@));
        }
    }
}

/// Opaque captured conversation archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversationSnapshot {
    pub conversation_id: String,
    pub archive_sha256: String,
    pub archive: Vec<u8>,
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;

/// Immutable public profile material, fetched by the control plane. No credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillArchive {
    pub sha256: String,
    pub bytes: Vec<u8>,
}

impl SkillArchive {
    pub fn validate(&self) -> crate::Result<()> {
        if self.bytes.is_empty()
            || self.bytes.len() > 64 * 1024 * 1024
            || self.sha256 != format!("{:x}", Sha256::digest(&self.bytes))
        {
            return Err(crate::AdapterError::Rejected(
                "skill archive size or digest is invalid".into(),
            ));
        }
        Ok(())
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReasoningEffort { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReasoningEffort { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PermissionLevel { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PermissionLevel { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RuntimeOptions { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RuntimeOptions { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentHomeRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentHomeRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentOpenRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentOpenRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentCloseRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentCloseRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentHomeRemoveRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentHomeRemoveRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeFile { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeFile { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for HomeSymlink { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for HomeSymlink { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentHomePlan { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentHomePlan { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentLaunch { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentLaunch { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
