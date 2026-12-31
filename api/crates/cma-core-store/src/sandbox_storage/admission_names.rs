//! Claimable Sandbox names read inside the caller's admission transaction.

use crate::CoreStore;
use layer2_core::sandbox::store::{allocated_sandbox_name, SandboxAdmissionName};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub mod rules;
use rules::{live_name_lookup, name_lookup_result};

impl CoreStore {
    /// Return the exact requested name when available, or the first free allocation.
    /// A taken exact name returns None.
    // formal: core — Query the exact name, or the allocated candidates in suffix order, on the supplied session and publish the first unoccupied one. | sandbox_storage::admission_names::rules::name_lookup_result
    pub async fn choose_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        requested: &SandboxAdmissionName,
    ) -> mongodb::error::Result<Option<String>> {
        match requested {
            SandboxAdmissionName::Exact(name) => {
                let observed = self.live_sandbox_name(session, owner, name).await;
                Ok(name_lookup_result(name, observed)?.cloned())
            }
            SandboxAdmissionName::Allocate(base) => {
                for number in 1_u64.. {
                    let candidate = allocated_sandbox_name(base, number)
                        .expect("admission names are validated before allocation");
                    let observed = self.live_sandbox_name(session, owner, &candidate).await;
                    if let Some(name) = name_lookup_result(candidate, observed)? {
                        return Ok(Some(name));
                    }
                }
                unreachable!("the numeric sandbox-name suffix space is unbounded")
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
