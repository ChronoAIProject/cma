//! Claimable Sandbox names read inside the caller's admission transaction.

use crate::CoreStore;
use layer2_core::sandbox::store::{allocated_sandbox_name, SandboxAdmissionName};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub mod rules;
use rules::{live_name_lookup, unoccupied_name};

impl CoreStore {
    /// Return the exact requested name when available, or the first free allocation.
    /// A taken exact name returns None.
    // formal: blocked — Query MongoDB candidates in suffix order on the supplied session and publish the first value accepted by unoccupied_name.
    pub async fn choose_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        requested: &SandboxAdmissionName,
    ) -> mongodb::error::Result<Option<String>> {
        match requested {
            SandboxAdmissionName::Exact(name) => {
                let row = self.live_sandbox_name(session, owner, name).await?;
                Ok(unoccupied_name(name, row).cloned())
            }
            SandboxAdmissionName::Allocate(base) => {
                for number in 1_u64.. {
                    let candidate = suffixed(base, number);
                    let row = self.live_sandbox_name(session, owner, &candidate).await?;
                    if let Some(name) = unoccupied_name(candidate, row) {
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

// formal: open — The Layer 2 string allocator owns suffix presentation and UTF-8 truncation. | allocated_sandbox_name
fn suffixed(base: &str, number: u64) -> String {
    allocated_sandbox_name(base, number).expect("admission names are validated before allocation")
}

#[cfg(test)]
mod tests {
    use super::suffixed;

    #[test]
    fn allocated_suffixes_preserve_the_name_limit_and_utf8() {
        assert_eq!(suffixed("research", 1), "research");
        assert_eq!(suffixed("research", 2), "research-2");
        let value = suffixed(&"é".repeat(32), 12);
        assert!(value.len() <= 64);
        assert!(value.ends_with("-12"));
    }
}
