//! Explicit, disabled-by-default batches for retained Agent tool transport.
use super::config_validation::parse_canonical_https_origin;
use crate::access_config_decision::{
    access_migration_bounds, access_wildcard_is_lone, all_access_agent_ids_valid,
    contains_access_value,
};

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAccessMigration {
    pub revision: u64,
    pub origin: String,
    pub agents: Vec<String>,
}

impl AgentAccessMigration {
    // formal: core — Match an exact Agent ID or the configured wildcard. | access_config_decision::contains_access_value
    pub fn includes(&self, agent: &str) -> bool {
        contains_access_value(&self.agents, agent, true)
    }
}

// formal: blocked — Read and decode the operator setting, apply the proved scope, then normalize the list. | access_boundary::retained_access_boundaries
pub fn parse(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Option<AgentAccessMigration>, String> {
    let key = "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION";
    let raw = lookup("CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION")?.unwrap_or_default();
    if raw.is_empty() {
        return Ok(None);
    }
    let mut value: AgentAccessMigration = serde_json::from_str(&raw)
        .map_err(|_| format!("{key} requires revision, origin and agents"))?;
    value.origin = parse_canonical_https_origin(key, &value.origin)?;
    let count = value.agents.len();
    let wildcard_first = value.agents.first().is_some_and(|id| id == "*");
    if !access_migration_bounds(value.revision, count)
        || (!access_wildcard_is_lone(count, wildcard_first)
            && !all_access_agent_ids_valid(&value.agents))
    {
        return Err(format!(
            "{key} needs revision >= 2 and 1-64 exact Agent IDs, or only '*'"
        ));
    }
    value.agents.sort();
    value.agents.dedup();
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_migration_bounds_the_original_agent_list_and_revision() {
        const ID: &str = "agt_0123456789abcdef0123456789abcdef";
        let read = |revision, count| {
            let raw = serde_json::json!({
                "revision": revision,
                "origin": "https://cma.example",
                "agents": vec![ID; count],
            });
            parse(&mut |_| Ok(Some(raw.to_string())))
        };
        assert_eq!(read(i64::MAX as u64, 64).unwrap().unwrap().agents, [ID],);
        let refusal = "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION needs revision >= 2 and 1-64 exact Agent IDs, or only '*'";
        assert_eq!(read(2, 65).unwrap_err(), refusal);
        assert_eq!(read(i64::MAX as u64 + 1, 1).unwrap_err(), refusal);
    }

    #[test]
    fn transport_migration_is_explicit_bounded_and_requires_a_later_revision() {
        assert!(parse(&mut |_| Ok(None)).unwrap().is_none());
        let id = "agt_0123456789abcdef0123456789abcdef";
        let valid = serde_json::json!({"revision":2,"origin":"https://cma.example","agents":[id]});
        let parsed = parse(&mut |_| Ok(Some(valid.to_string())))
            .unwrap()
            .unwrap();
        assert!(parsed.includes(id));
        assert!(!parsed.includes("agt_other"));
        for invalid in [
            serde_json::json!({"revision":1,"origin":"https://cma.example","agents":[id]}),
            serde_json::json!({"revision":2,"origin":"http://cma.example","agents":[id]}),
            serde_json::json!({"revision":2,"origin":"https://cma.example/path","agents":[id]}),
            serde_json::json!({"revision":2,"origin":"https://cma.example","agents":[]}),
            serde_json::json!({"revision":2,"origin":"https://cma.example","agents":["*",id]}),
            serde_json::json!({"revision":2,"origin":"https://cma.example","agents":["agt_wrong"]}),
        ] {
            assert!(parse(&mut |_| Ok(Some(invalid.to_string()))).is_err());
        }
        let all = serde_json::json!({"revision":3,"origin":"https://cma.example","agents":["*"]});
        assert!(parse(&mut |_| Ok(Some(all.to_string())))
            .unwrap()
            .unwrap()
            .includes(id));
    }
}
