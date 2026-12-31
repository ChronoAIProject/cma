//! Database credential policy is explicit. Shared-schema deployments retain
//! service-owned collections but do not claim database account isolation.
pub use cma_service_migrations::mongodb_authority::{
    is_readonly_get_parameter_privilege, verify_shared_schema,
};

mod environment;

#[cfg(verus_keep_ghost)]
pub use environment::resolve_env_observation;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongodb_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MongoAuthorityMode {
    #[default]
    Isolated,
    SharedSchema,
}

impl MongoAuthorityMode {
    /// Rule — Only the exact shared-schema value opts in to shared authority.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_mode_result(value, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn parse(value: Option<&str>) -> Result<Self, &'static str> {
        let Some(value) = value else {
            return Ok(Self::Isolated);
        };
        if value == "isolated" {
            Ok(Self::Isolated)
        } else if value == "shared-schema" {
            Ok(Self::SharedSchema)
        } else {
            Err("MongoDB authority mode must be isolated or shared-schema")
        }
    }

    // formal: core — Return the mode resolved from one environment observation. | process environment | The standard library distinguishes absence and invalid encoding. | mongodb_authority::environment::resolve_env_observation
    pub fn from_env(key: &str) -> Result<Self, &'static str> {
        let value = std::env::var(key);
        environment::resolve_env_observation(match &value {
            Ok(value) => Ok(Some(value.as_str())),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => Err(()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, Document};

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

    #[test]
    fn only_the_exact_read_only_get_parameter_cluster_privilege_is_accepted() {
        let exact = doc! {"resource":{"cluster":true},"actions":["getParameter"]};
        assert!(is_readonly_get_parameter_privilege(&exact));
        // Cluster-wide or malformed grants: refused by the helper and by the
        // shared-schema check alike.
        let refused = [
            doc! {"resource":{"cluster":true},"actions":["setParameter"]},
            doc! {"resource":{"cluster":true},"actions":["getParameter","setParameter"]},
            doc! {"resource":{"cluster":true},"actions":["getParameter","getParameter"]},
            doc! {"resource":{"cluster":true},"actions":["getParameter"],"extra":true},
            doc! {"resource":{"cluster":true},"actions":["listDatabases"]},
            doc! {"resource":{"cluster":true},"actions":[]},
            doc! {"resource":{"cluster":true,"db":"cma"},"actions":["getParameter"]},
            doc! {"resource":{"cluster":false},"actions":["getParameter"]},
            doc! {"resource":{"cluster":1},"actions":["getParameter"]},
            doc! {"resource":{"anyResource":true},"actions":["getParameter"]},
            doc! {"resource":{"db":"other","collection":""},"actions":["getParameter"]},
            doc! {"resource":{"cluster":true},"actions":[1]},
            doc! {"resource":{"cluster":true}},
            doc! {"actions":["getParameter"]},
        ];
        for grant in &refused {
            assert!(!is_readonly_get_parameter_privilege(grant), "{grant}");
        }
        // A database grant is never mistaken for the cluster privilege.
        let database = doc! {"resource":{"db":"cma","collection":""},"actions":["getParameter"]};
        assert!(!is_readonly_get_parameter_privilege(&database));

        let role = doc! {"privileges":[{"resource":{"db":"cma","collection":"im_images"},"actions":["find","insert"]}]};
        let required =
            doc! {"resource":{"db":"cma","collection":"im_images"},"actions":["find","insert"]};
        let status = |grants: Vec<Document>| doc! {"authInfo":{"authenticatedUsers":[{"user":"runtime","db":"admin"}],"authenticatedUserPrivileges":grants}};
        assert!(
            verify_shared_schema(&status(vec![required.clone(), exact.clone()]), "cma", &role)
                .is_ok()
        );
        for grant in refused {
            let granted = status(vec![required.clone(), grant.clone()]);
            assert!(
                verify_shared_schema(&granted, "cma", &role).is_err(),
                "{grant}"
            );
        }
        // The privilege never stands in for a required database grant.
        assert!(verify_shared_schema(&status(vec![exact]), "cma", &role).is_err());
    }
}
