//! Explicit, disabled-by-default batches for retained Agent tool transport.
use super::config_validation::parse_canonical_https_origin;
use crate::access_config_decision::contains_access_value;
use crate::config_access_plan::access_migration_agents;
use crate::domain_config_decision::nonempty_setting;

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

// formal: core — Decode the nonempty setting and canonical HTTPS origin, then validate the original revision and Agent list. | config_access_plan::access_migration_agents
pub fn parse(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Option<AgentAccessMigration>, String> {
    let key = "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION";
    let configured = lookup(key)?;
    let Some(raw) = nonempty_setting(configured.as_deref()) else {
        return Ok(None);
    };
    let mut value: AgentAccessMigration = serde_json::from_str(raw)
        .map_err(|_| format!("{key} requires revision, origin and agents"))?;
    value.origin = parse_canonical_https_origin(key, &value.origin)?;
    let agents = access_migration_agents(value.revision, &value.agents).ok_or_else(|| {
        format!("{key} needs revision >= 2 and 1-64 exact Agent IDs, or only '*'")
    })?;
    value.agents = agents.into_iter().map(str::to_owned).collect();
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
