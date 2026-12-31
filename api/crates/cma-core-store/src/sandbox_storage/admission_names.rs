//! Claimable Sandbox names read inside the caller's admission transaction.

use crate::CoreStore;
use layer2_core::sandbox::store::{allocated_sandbox_name, SandboxAdmissionName};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub mod rules;
use rules::{first_candidate, live_name_lookup, name_step, NameCandidate, NameMode, NameStep};

impl CoreStore {
    /// Return the exact requested name when available, or the first free allocation.
    /// A taken exact name returns None.
    // formal: core — Look up the exact name, or the allocated names in the order of their numbers, on the supplied session. | sandbox_storage::admission_names::rules::name_step
    pub async fn choose_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        requested: &SandboxAdmissionName,
    ) -> mongodb::error::Result<Option<String>> {
        let (mode, name) = name_request(requested);
        let mut asked = first_candidate(mode);
        loop {
            let candidate = match asked {
                NameCandidate::Requested => name.to_owned(),
                NameCandidate::Numbered(number) => allocated_sandbox_name(name, number)
                    .expect("admission names are validated before allocation"),
            };
            let observed = self.live_sandbox_name(session, owner, &candidate).await;
            match name_step(asked, candidate, observed)? {
                NameStep::Free(name) => return Ok(Some(name)),
                NameStep::Taken => return Ok(None),
                NameStep::Next(next) => asked = next,
                NameStep::Exhausted => {
                    unreachable!("the numeric sandbox-name suffix space is unbounded")
                }
            }
        }
    }

    // formal: core — Query the exact live name on the caller session and observe the original ID-only document. | MongoDB find_one | Keep the original owner, name and retired marker. | sandbox_storage::admission_names::rules::live_name_lookup
    async fn live_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        name: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        let (filter, projection) = live_name_documents(owner, name);
        self.sandboxes()
            .find_one(filter)
            .projection(projection)
            .session(session)
            .await
    }
}

/// The kind of a request and the name that it carries.
// formal: blocked — Name the two kinds of request and hand out the name unchanged. | Layer 2 SandboxAdmissionName | Decided by sandbox_storage::admission_names::rules::first_candidate. | admission_names::each_request_keeps_its_kind_and_name
pub fn name_request(requested: &SandboxAdmissionName) -> (NameMode, &str) {
    match requested {
        SandboxAdmissionName::Exact(name) => (NameMode::Exact, name),
        SandboxAdmissionName::Allocate(base) => (NameMode::Allocate, base),
    }
}

/// Match only the original owner and candidate among retained live names.
// formal: core — Render the checked identity and ID projection as BSON. | BSON Document | Use the existing null retired marker. | sandbox_storage::admission_names::rules::live_name_lookup
pub fn live_name_documents(owner: &str, name: &str) -> (Document, Document) {
    let plan = live_name_lookup(owner, name);
    let (owner_field, owner) = plan.owner;
    let (name_field, name) = plan.name;
    let (id, include) = plan.projection;
    (
        doc! { owner_field: owner, name_field: name, (plan.retired_at): Bson::Null },
        doc! { id: include },
    )
}

#[cfg(test)]
mod tests {
    use super::allocated_sandbox_name;

    #[test]
    fn allocated_suffixes_preserve_the_name_limit_and_utf8() {
        assert_eq!(
            allocated_sandbox_name("research", 1).as_deref(),
            Some("research")
        );
        assert_eq!(
            allocated_sandbox_name("research", 2).as_deref(),
            Some("research-2")
        );
        let value = allocated_sandbox_name(&"é".repeat(32), 12).unwrap();
        assert_eq!(
            value.as_bytes(),
            format!("{}-12", "é".repeat(30)).as_bytes()
        );
        assert!(value.len() <= 64);
        assert!(value.ends_with("-12"));
    }
}
