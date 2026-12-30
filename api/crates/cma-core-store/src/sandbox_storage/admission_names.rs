//! Claimable Sandbox names read inside the caller's admission transaction.

use crate::CoreStore;
use layer2_core::sandbox::store::{allocated_sandbox_name, SandboxAdmissionName};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub mod rules;
use rules::unoccupied_name;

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

    // formal: blocked — Read the original live-name projection from MongoDB using the caller session.
    async fn live_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        name: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.sandboxes()
            .find_one(doc! { "owner": owner, "name": name, "retired_at": Bson::Null })
            .projection(doc! { "_id": 1 })
            .session(session)
            .await
    }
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
