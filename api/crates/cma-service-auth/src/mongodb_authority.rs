//! Database credential policy is explicit. Shared-schema deployments retain
//! service-owned collections but do not claim database account isolation.
use mongodb::bson::Document;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MongoAuthorityMode {
    #[default]
    Isolated,
    SharedSchema,
}

impl MongoAuthorityMode {
    pub fn parse(value: Option<&str>) -> Result<Self, &'static str> {
        match value {
            None | Some("isolated") => Ok(Self::Isolated),
            Some("shared-schema") => Ok(Self::SharedSchema),
            Some(_) => Err("MongoDB authority mode must be isolated or shared-schema"),
        }
    }

    pub fn from_env(key: &str) -> Result<Self, &'static str> {
        match std::env::var(key) {
            Ok(value) => Self::parse(Some(&value)),
            Err(std::env::VarError::NotPresent) => Self::parse(None),
            Err(_) => Err("MongoDB authority mode must be valid UTF-8"),
        }
    }
}

/// Verify required operations against actual effective grants. A shared account
/// may access other collections in the selected database; cluster/global and
/// other-database authorities are still refused. This does not rewrite grants.
pub fn verify_shared_schema(
    status: &Document,
    database: &str,
    required_role: &Document,
) -> Result<(), &'static str> {
    cma_service_migrations::mongodb_authority::verify_shared_schema(status, database, required_role)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn shared_schema_requires_explicit_mode_and_actual_database_grants() {
        assert_eq!(
            MongoAuthorityMode::parse(None),
            Ok(MongoAuthorityMode::Isolated)
        );
        assert_eq!(
            MongoAuthorityMode::parse(Some("shared-schema")),
            Ok(MongoAuthorityMode::SharedSchema)
        );
        for value in ["", "true", "shared", "shared-schema "] {
            assert!(MongoAuthorityMode::parse(Some(value)).is_err());
        }
        let role = doc! {"privileges":[{"resource":{"db":"cma","collection":"im_images"},"actions":["find","insert"]}]};
        let status = |resource: Document, actions: Vec<&str>| doc! {"authInfo":{"authenticatedUsers":[{"user":"runtime","db":"admin"}],"authenticatedUserPrivileges":[{"resource":resource,"actions":actions}]}};
        assert!(verify_shared_schema(
            &status(
                doc! {"db":"cma","collection":""},
                vec!["find", "insert", "collMod"]
            ),
            "cma",
            &role
        )
        .is_ok());
        assert!(verify_shared_schema(
            &status(
                doc! {"db":"cma","collection":"im_images"},
                vec!["find", "insert"]
            ),
            "cma",
            &role
        )
        .is_ok());
        for (resource, actions) in [
            (doc! {"db":"cma","collection":""}, vec!["find"]),
            (doc! {"db":"other","collection":""}, vec!["find", "insert"]),
            (
                doc! {"db":"cma","collection":"eg_channel_records"},
                vec!["find", "insert"],
            ),
            (doc! {"anyResource":true}, vec!["find", "insert"]),
        ] {
            assert!(verify_shared_schema(&status(resource, actions), "cma", &role).is_err());
        }
        let mut unauthenticated = status(doc! {"db":"cma","collection":""}, vec!["find", "insert"]);
        unauthenticated
            .get_document_mut("authInfo")
            .unwrap()
            .insert("authenticatedUsers", Vec::<Document>::new());
        assert!(verify_shared_schema(&unauthenticated, "cma", &role).is_err());
    }
}
