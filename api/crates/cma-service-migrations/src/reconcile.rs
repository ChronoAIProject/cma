//! Explicit operator receipts for activation and uncertain dispatched effects.
use super::*;

impl Runner {
    async fn operator(&self) -> Result<Document> {
        let response = self
            .db
            .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
            .await
            .map_err(database_error)?;
        authenticated_operator(&response, self.db.name(), self.rows.name())
    }

    /// The operator attests that all pre-ledger migrators and their server-side
    /// commands have drained, and their DDL execution credentials are fenced.
    pub async fn activate(&self, evidence: &str) -> Result<()> {
        validate_evidence(evidence)?;
        let operator = self.operator().await?;
        self.initialize().await?;
        let mut session = transaction::start(&self.db).await?;
        let result = async {
            let row = self.rows.find_one_and_update(doc! {"_id":"runner","strict":false,"pending":false,"holder":"","active":Bson::Null}, doc! {"$set":{"strict":true},"$inc":{"fence":1_i64}}).session(&mut session).await.map_err(database_error)?.ok_or("an unfinished legacy migration or prior activation exists")?;
            self.rows.insert_one(doc! {"_id":"activation","kind":"activation","schema":SCHEMA,"database":self.db.name(),"service":self.service,"operator":operator,"evidence":evidence,"legacy_fence":row.get_i64("fence").map_err(|_| "invalid migration fence")?}).session(&mut session).await.map_err(database_error)?;
            Ok(())
        }.await;
        match result {
            Ok(()) => transaction::commit(session).await,
            Err(reason) => Err(transaction::abort_after(session, "activate", reason).await),
        }
    }

    /// A receipt addresses only the observed pending command, holder and fence.
    pub async fn reconcile(
        &self,
        manifest: Manifest,
        attempt: &str,
        fence: i64,
        command: &str,
        evidence: &str,
    ) -> Result<()> {
        self.verify_manifest(manifest)?;
        validate_evidence(evidence)?;
        let operator = self.operator().await?;
        self.preflight().await?;
        let mut session = transaction::start(&self.db).await?;
        let result = async {
            let row = self.rows.find_one_and_update(doc! {"_id":"runner","service":self.service,"active":manifest.id,"checksum":manifest.checksum(),"holder":attempt,"fence":fence,"pending":true,"pending_checksum":command,"$expr":{"$lte":["$expires_at","$$NOW"]}}, doc! {"$set":{"pending":false,"pending_checksum":Bson::Null,"pending_label":Bson::Null,"pending_command":Bson::Null,"holder":""},"$inc":{"fence":1_i64}}).session(&mut session).await.map_err(database_error)?.ok_or("pending command or expired fence changed")?;
            let label = row.get_str("pending_label").map_err(|_| "pending command label missing")?;
            self.rows.insert_one(doc! {"_id":format!("reconciled:{attempt}:{fence}"),"kind":"reconciliation","schema":SCHEMA,"database":self.db.name(),"service":self.service,"migration":manifest.id,"checksum":manifest.checksum(),"attempt":attempt,"fence":fence,"command":command,"label":label,"descriptor":row.get_document("pending_command").map_err(|_| "pending command missing")?,"operator":operator,"evidence":evidence}).session(&mut session).await.map_err(database_error)?;
            self.rows.update_one(doc! {"_id":attempt,"kind":"attempt","outcome":"running","fence":fence}, vec![doc! {"$set":{"outcome":"interrupted","finished_at":"$$NOW"}}]).session(&mut session).await.map_err(database_error)?;
            Ok(())
        }.await;
        match result {
            Ok(()) => transaction::commit(session).await,
            Err(reason) => Err(transaction::abort_after(session, "reconcile", reason).await),
        }
    }
}

fn authenticated_operator(response: &Document, database: &str, ledger: &str) -> Result<Document> {
    mongodb_authority::verify_shared_schema(response, database, &operator_role(database, ledger))
        .map_err(|_| "service-local migration operator privileges required")?;
    let info = response
        .get_document("authInfo")
        .map_err(|_| "operator identity unavailable")?;
    let users = info
        .get_array("authenticatedUsers")
        .map_err(|_| "operator identity unavailable")?;
    users
        .first()
        .and_then(Bson::as_document)
        .cloned()
        .ok_or("operator identity unavailable")
}

fn validate_evidence(evidence: &str) -> Result<()> {
    if evidence.trim().is_empty() || evidence.len() > 2048 {
        return Err("a bounded reviewed drain evidence reference is required");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_privileges_require_exactly_one_authenticated_user() {
        let first = doc! {"user":"first", "db":"fixture"};
        let second = doc! {"user":"second", "db":"fixture"};
        for ledger in [crate::tests::LEDGER, "secondary_migration_ledger"] {
            let role = operator_role("fixture", ledger);
            for (users, expected) in [
                (vec![first.clone()], true),
                (vec![], false),
                (vec![first.clone(), second.clone()], false),
            ] {
                let status = doc! {"authInfo":{
                    "authenticatedUsers": users,
                    "authenticatedUserPrivileges": role.get_array("privileges").unwrap().clone(),
                }};
                let identity = authenticated_operator(&status, "fixture", ledger);
                if expected {
                    assert_eq!(identity, Ok(first.clone()));
                } else {
                    assert_eq!(
                        identity,
                        Err("service-local migration operator privileges required")
                    );
                }
            }
        }
    }
}
