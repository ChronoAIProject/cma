#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_links_spec.rs");
use super::recipients::{self, Audience, IdFacts};
use super::ResourceShare;
#[allow(unused_imports)]
use crate::text::proof_annotations::*;
use crate::SubjectId;
use recipient_input_selection::{
    share_link_accepted_inputs, share_link_audience_inputs, AudienceInputs,
};
use serde::{Deserialize, Serialize};

pub(super) mod recipient_input_selection;

#[cfg(test)]
mod audience_fact_pins;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentShareAudience {
    Public,
    Organization { organization_id: SubjectId },
    Users { subjects: Vec<SubjectId> },
}
macro_rules! prove_audience_projection {
    ($audience:expr, $kind:expr, $facts:ident) => {
        proof! {
            let audience = $audience;
            let kind = $kind;
            let facts = $facts@;
            assert(audience_facts_projection(audience, kind, facts));
            match audience {
                AgentShareAudience::Public => {},
                AgentShareAudience::Organization { organization_id } => {
                    assert(recipients::clean_id(facts[0]) == clean_subject(organization_id));
                    assert(recipients::distinct_ids(facts));
                },
                AgentShareAudience::Users { subjects } => {
                    if subjects@.len() <= 100 {
                        assert(subjects@.take(subjects@.len() as int) =~= subjects@);
                        assert forall |i: int| 0 <= i < facts.len() implies
                            recipients::clean_id(#[trigger] facts[i]) == clean_subject(&subjects@[i]) by {
                            assert(id_projection(&subjects@[i], facts[i]));
                        }
                        let inputs = subjects@;
                        assert(projected_ids(inputs, facts));
                        if distinct_subjects(inputs) {
                            assert forall |i: int, j: int| 0 <= i < j < facts.len() implies
                                !recipients::same_bytes((#[trigger] facts[i]).bytes, (#[trigger] facts[j]).bytes) by {
                                assert(subject_bytes(&inputs[i]) != subject_bytes(&inputs[j]));
                            }
                            assert(recipients::distinct_ids(facts));
                        }
                        if recipients::distinct_ids(facts) {
                            assert forall |i: int, j: int| 0 <= i < j < inputs.len() implies
                                subject_bytes(&(#[trigger] inputs[i])) != subject_bytes(&(#[trigger] inputs[j])) by {
                                assert(!recipients::same_bytes(facts[i].bytes, facts[j].bytes));
                            }
                            assert(distinct_subjects(inputs));
                        }
                        if recipients::audience_rule(kind, facts) {
                            assert forall |i: int| 0 <= i < inputs.len() implies
                                clean_subject(&(#[trigger] inputs[i])) by {
                                assert(recipients::clean_id(facts[i]));
                            }
                        }
                        if share_audience_valid(audience) {
                            assert forall |i: int| 0 <= i < facts.len() implies
                                recipients::clean_id(#[trigger] facts[i]) by {
                                assert(clean_subject(&inputs[i]));
                            }
                        }
                        assert(recipients::distinct_ids(facts) == distinct_subjects(subjects@));
                    }
                },
            }
            assert(recipients::audience_rule(kind, facts) == share_audience_valid(audience));
        }
    };
}

impl AgentShareAudience {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == share_audience_valid(self)))]
    pub fn validate(&self) -> bool {
        let (kind, ids) = audience_facts(self);
        let valid = recipients::audience(kind, &ids);
        prove_audience_projection!(self, kind, ids);
        valid
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures audience_org(self, r)))]
    pub fn organization(&self) -> Option<&SubjectId> {
        match self {
            Self::Organization { organization_id } => Some(organization_id),
            _ => None,
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == subject_allowed(self, subject)))]
    pub fn allows_subject(&self, subject: &SubjectId) -> bool {
        match self {
            Self::Users { subjects } => subjects.contains(subject),
            _ => true,
        }
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentShareLink {
    pub audience: AgentShareAudience,
    pub token_sha256: String,
    /// Individual records belong to this link; revoking it invalidates every
    /// accepted recipient without changing another link to the same Agent.
    pub accepted_subjects: Vec<SubjectId>,
}
impl AgentShareLink {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == share_link_valid(self)))]
    pub fn validate(&self) -> bool {
        let (kind, ids) = audience_facts(&self.audience);
        let accepted = collect_id_facts(share_link_accepted_inputs(self));
        let digest: &str = self.token_sha256.as_str();
        let digest = digest.as_bytes();
        let valid = recipients::link(kind, &ids, digest, &accepted);
        prove_audience_projection!(&self.audience, kind, ids);
        proof! {
            let subjects = self.accepted_subjects@;
            if share_audience_valid(&self.audience) && subjects.len() <= 1000 {
                assert(subjects.take(subjects.len() as int) =~= subjects);
                assert(projected_ids(subjects, accepted@));
                let measured = accepted@;
                assert(projected_ids(subjects, measured));
                if distinct_subjects(subjects) {
                    assert forall |i: int, j: int| 0 <= i < j < measured.len() implies
                        !recipients::same_bytes((#[trigger] measured[i]).bytes, (#[trigger] measured[j]).bytes) by {
                        assert(subject_bytes(&subjects[i]) != subject_bytes(&subjects[j]));
                    }
                    assert(recipients::distinct_ids(measured));
                }
                if recipients::distinct_ids(measured) {
                    assert forall |i: int, j: int| 0 <= i < j < subjects.len() implies
                        subject_bytes(&(#[trigger] subjects[i])) != subject_bytes(&(#[trigger] subjects[j])) by {
                        assert(!recipients::same_bytes(measured[i].bytes, measured[j].bytes));
                    }
                    assert(distinct_subjects(subjects));
                }
                assert(recipients::distinct_ids(accepted@) == distinct_subjects(subjects));
                assert forall |i: int| 0 <= i < accepted@.len() implies
                    recipients::accepted_id(kind, ids@, #[trigger] accepted@[i])
                        == accepted_subject(&self.audience, &subjects[i]) by {
                    assert(id_projection(&subjects[i], accepted@[i]));
                    if let AgentShareAudience::Users { subjects: allowed } = &self.audience {
                        assert(allowed@.take(allowed@.len() as int) =~= allowed@);
                        assert forall |j: int| 0 <= j < ids@.len() implies
                            recipients::same_bytes((#[trigger] ids@[j]).bytes, accepted@[i].bytes)
                                == (subject_bytes(&allowed@[j]) == subject_bytes(&subjects[i])) by {
                            assert(id_projection(&allowed@[j], ids@[j]));
                        }
                        if recipients::accepted_id(kind, ids@, accepted@[i]) {
                            let j = choose |j: int| 0 <= j < ids@.len()
                                && recipients::same_bytes((#[trigger] ids@[j]).bytes, accepted@[i].bytes);
                            assert(subject_bytes(&allowed@[j]) == subject_bytes(&subjects[i]));
                        }
                        if accepted_subject(&self.audience, &subjects[i]) {
                            let j = choose |j: int| 0 <= j < allowed@.len()
                                && subject_bytes(&(#[trigger] allowed@[j])) == subject_bytes(&subjects[i]);
                            assert(recipients::same_bytes(ids@[j].bytes, accepted@[i].bytes));
                        }
                    }
                }
                if valid {
                    assert forall |i: int| 0 <= i < subjects.len() implies
                        accepted_subject(&self.audience, &(#[trigger] subjects[i])) by {
                        assert(recipients::accepted_id(kind, ids@, accepted@[i]));
                    }
                }
                if share_link_valid(self) {
                    assert forall |i: int| 0 <= i < accepted@.len() implies
                        recipients::accepted_id(kind, ids@, #[trigger] accepted@[i]) by {
                        assert(accepted_subject(&self.audience, &subjects[i]));
                    }
                }
            }
        }
        valid
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures audience_facts_projection(audience, r.0, r.1@)))]
pub fn audience_facts(audience: &AgentShareAudience) -> (Audience, Vec<IdFacts<'_>>) {
    match share_link_audience_inputs(audience) {
        AudienceInputs::Public => (Audience::Public, Vec::new()),
        AudienceInputs::Organization(organization_id) => {
            (Audience::Organization, vec![id_facts(organization_id)])
        }
        AudienceInputs::Users(subjects) => (Audience::Users, collect_id_facts(subjects)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures projected_ids(ids@, r@)))]
pub fn collect_id_facts(ids: &[SubjectId]) -> Vec<IdFacts<'_>> {
    let mut facts = Vec::with_capacity(ids.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index == facts@.len() <= ids@.len(),
            forall |i: int| 0 <= i < index ==> id_projection(&ids@[i], #[trigger] facts@[i]),
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        facts.push(id_facts(&ids[index]));
        index += 1;
    }
    facts
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_projection(id, r)))]
pub fn id_facts(id: &SubjectId) -> IdFacts<'_> {
    let text = id.as_str();
    IdFacts {
        bytes: text.as_bytes(),
        trimmed: crate::text::trimmed_byte_len(text),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures digest_text_valid(digest, r)))]
pub fn digest_valid(digest: &str) -> bool {
    recipients::lower_hex64(digest.as_bytes())
}

impl ResourceShare {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == incoming_recipient(self, subject, organizations)))]
    pub fn incoming_for(&self, subject: &SubjectId, organizations: &[SubjectId]) -> bool {
        match &self.link {
            Some(link) => {
                let member = link.audience.organization().map(
                    #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == listed(organizations@, *org)))]
                    |org| organizations.contains(org),
                );
                recipients::incoming(
                    true,
                    link.accepted_subjects.contains(subject),
                    member,
                    false,
                )
            }
            None => recipients::incoming(
                false,
                false,
                None,
                organizations.contains(&self.target_org_id),
            ),
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures share_org(self, r)))]
    pub fn organization_recipient(&self) -> Option<&SubjectId> {
        match &self.link {
            Some(link) => link.audience.organization(),
            None => Some(&self.target_org_id),
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentShareAudience { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentShareAudience { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AgentShareLink { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AgentShareLink { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
