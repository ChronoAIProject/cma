//! Claimable Sandbox names read inside the caller's admission transaction.

use crate::CoreStore;
use layer2_core::sandbox::store::{allocated_sandbox_name, SandboxAdmissionName};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

impl CoreStore {
    /// Return the exact requested name when available, or the first free allocation.
    /// A taken exact name returns None.
    pub async fn choose_sandbox_name(
        &self,
        session: &mut ClientSession,
        owner: &str,
        requested: &SandboxAdmissionName,
    ) -> mongodb::error::Result<Option<String>> {
        match requested {
            SandboxAdmissionName::Exact(name) => {
                if self.sandbox_name_exists(session, owner, name).await? {
                    Ok(None)
                } else {
                    Ok(Some(name.clone()))
                }
            }
            SandboxAdmissionName::Allocate(base) => {
                for number in 1_u64.. {
                    let candidate = suffixed(base, number);
                    if !self.sandbox_name_exists(session, owner, &candidate).await? {
                        return Ok(Some(candidate));
                    }
                }
                unreachable!("the numeric sandbox-name suffix space is unbounded")
            }
        }
    }

    async fn sandbox_name_exists(
        &self,
        session: &mut ClientSession,
        owner: &str,
        name: &str,
    ) -> mongodb::error::Result<bool> {
        self.sandboxes()
            .find_one(doc! { "owner": owner, "name": name, "retired_at": Bson::Null })
            .projection(doc! { "_id": 1 })
            .session(session)
            .await
            .map(|row| row.is_some())
    }
}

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
