use cma_core_store::retained_revive_agents::rules::{
    paused_agent_lineage_matches, ready_agent_settlement, retained_page_complete,
    revive_agent_query_limit, revive_agent_slot_available, roster_step, roster_workspace_matches,
    AgentPublication, PausedAgentLineage, ReadyAgentSettlement, RosterStep, SettlementLease, SettlementOperation,
    SettlementRequest,
};
use vstd::prelude::*;

verus! {
    pub fn check_revive_agent_query_limit(capacity: u32) {
        let limit = revive_agent_query_limit(capacity);
        let full = revive_agent_query_limit(256);
        let empty = revive_agent_query_limit(0);
        assert(limit as int > capacity as int && limit as int <= capacity as int + 1 && full == 257 && empty == 1); // checks revive_agent_query_limit_rule as retained_revive_agent_limit with retained_revive_agents_client::check_revive_agent_query_limit in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }

    pub fn check_revive_agent_slot(captured: usize, capacity: u32) {
        let available = revive_agent_slot_available(captured, capacity);
        let last = revive_agent_slot_available(255, 256);
        let full = revive_agent_slot_available(256, 256);
        let empty = revive_agent_slot_available(0, 0);
        assert((available ==> (captured as int) < capacity as int) && last && !full && !empty); // checks revive_agent_slot_rule as retained_revive_agent_slot with retained_revive_agents_client::check_revive_agent_slot in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }

    pub fn check_paused_agent_lineage(lineage: &PausedAgentLineage<'_>, sandbox_id: &str, owner: &str) {
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("owner");
            reveal_strlit("paused");
            reveal_strlit("ready");
            reveal_strlit("other");
        }
        let exact = PausedAgentLineage { sandbox_id: "sandbox", owner: "owner", status: "paused" };
        let ready = PausedAgentLineage { sandbox_id: "sandbox", owner: "owner", status: "ready" };
        let foreign = PausedAgentLineage { sandbox_id: "sandbox", owner: "other", status: "paused" };
        let accepted = paused_agent_lineage_matches(lineage, sandbox_id, owner);
        let matches = paused_agent_lineage_matches(&exact, "sandbox", "owner");
        let wrong_status = paused_agent_lineage_matches(&ready, "sandbox", "owner");
        let wrong_owner = paused_agent_lineage_matches(&foreign, "sandbox", "owner");
        assert((accepted ==> lineage.sandbox_id@ == sandbox_id@ && lineage.owner@ == owner@ && lineage.status@ == "paused"@) && matches && !wrong_status && !wrong_owner); // checks paused_agent_lineage_rule as retained_revive_agent_lineage with retained_revive_agents_client::check_paused_agent_lineage in retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
    }

    pub fn check_roster_workspace(stored: (&str, &str), sandbox_id: &str, owner: &str) {
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let accepted = roster_workspace_matches(stored, sandbox_id, owner);
        let matches = roster_workspace_matches(("sandbox", "owner"), "sandbox", "owner");
        let wrong_sandbox = roster_workspace_matches(("other", "owner"), "sandbox", "owner");
        let wrong_owner = roster_workspace_matches(("sandbox", "other"), "sandbox", "owner");
        assert((accepted ==> stored.0@ == sandbox_id@ && stored.1@ == owner@) && matches && !wrong_sandbox && !wrong_owner); // checks roster_workspace_rule as retained_roster_workspace with retained_revive_agents_client::check_roster_workspace in retained_revive_agents::a_pause_roster_refuses_a_foreign_or_unfinished_workspace
    }

    pub fn check_ready_agent_settlement(
        current: &str,
        next: &str,
        lease: &SettlementLease<'_>,
        request: &SettlementRequest<'_>,
    ) {
        proof {
            reveal_strlit("paused");
            reveal_strlit("ready");
            reveal_strlit("park");
            reveal_strlit("revive");
        }
        let child = SettlementLease {
            operation: SettlementOperation { id: "park", kind: 1 },
            fence: 18,
        };
        let revive = SettlementRequest {
            operation: SettlementOperation { id: "revive", kind: 2 },
            predecessor: Some(SettlementOperation { id: "park", kind: 1 }),
        };
        let other_kind = SettlementRequest {
            operation: SettlementOperation { id: "revive", kind: 2 },
            predecessor: Some(SettlementOperation { id: "park", kind: 3 }),
        };
        let recorded = ready_agent_settlement("paused", "ready", Some(&child), Some(&revive));
        let refused = ready_agent_settlement("paused", "ready", Some(&child), Some(&other_kind));
        let omitted = ready_agent_settlement("paused", "ready", Some(&child), None);
        let actual = ready_agent_settlement(current, next, Some(lease), Some(request));
        let ghost exact = (match actual {
                ReadyAgentSettlement::Record { operation_id, fence } =>
                    current@ == "paused"@ && next@ == "ready"@
                        && fence == lease.fence && fence > 0 && operation_id@ == lease.operation.id@,
                _ => true,
            })
            && (match recorded {
                ReadyAgentSettlement::Record { operation_id, fence } =>
                    operation_id@ == "park"@ && fence == 18,
                _ => false,
            })
            && refused is Conflict
            && omitted is Skip;
        assert(exact); // checks ready_agent_settlement_rule as retained_ready_agent_settlement with retained_revive_agents_client::check_ready_agent_settlement in retained_revive_agents::retained_ready_agent_settlement_encodes_only_authorized_child
    }

    pub fn check_retained_page(id: u64, error: u8) {
        let last = retained_page_complete(None::<Result<u64, u8>>);
        let longer = retained_page_complete::<u64, u8>(Some(Ok(id)));
        let malformed = retained_page_complete::<u64, u8>(Some(Err(error)));
        let ghost exact = last == Ok::<bool, u8>(true) && longer == Ok::<bool, u8>(false) && malformed == Err::<bool, u8>(error);
        assert(exact); // checks retained_page_rule with retained_revive_agents_client::check_retained_page in retained_revive_agents::retained_agent_page_validates_ids_before_probing_overflow
    }

    pub fn check_roster_step(rows: usize) {
        let satisfied = roster_step(false, rows, 32);
        let waiting = roster_step(true, rows, 32);
        let short = roster_step(true, 31, 32);
        let full = roster_step(true, 32, 32);
        let ghost exact = satisfied is Complete && short is Conflict && full is ReadNext
            && (if rows < 32 { waiting is Conflict } else { waiting is ReadNext });
        assert(exact); // checks roster_step_rule with retained_revive_agents_client::check_roster_step in retained_revive_agents::a_short_roster_page_cannot_leave_a_profile_waiting
    }

    pub fn check_publication_effect(attachment: Option<u8>, id: &str, lease: Option<u16>) {
        let parked = AgentPublication::<u8, u16>::PauseAdmission.effect();
        let restored = AgentPublication::<u8, u16>::PauseCancellation.effect();
        let updated = AgentPublication::<u8, u16>::UpdateAdmission.effect();
        let revived = AgentPublication::Revive(attachment, id, lease).effect();
        let target = AgentPublication::<u8, u16>::UpdateTarget(attachment, id).effect();
        let rollback = AgentPublication::<u8, u16>::UpdateRollback(attachment, id).effect();
        assert(parked@ == "pause.park_agent"@ && restored@ == "pause.restore_agent"@ && updated@ == "update.park_agent"@ && revived@ == "revive.publish_agent"@ && target@ == "update.publish_target_agent"@ && rollback@ == "update.publish_rollback_agent"@); // checks publication_effect_rule with retained_revive_agents_client::check_publication_effect in retained_revive_agents::retained_publication_preserves_effect_and_attachment
    }

    pub fn check_publication_attachment(attachment: Option<u8>, id: &str, lease: Option<u16>) {
        let parked = AgentPublication::<u8, u16>::PauseAdmission.attachment();
        let revived = AgentPublication::Revive(attachment, id, lease).attachment();
        let target = AgentPublication::<u8, u16>::UpdateTarget(attachment, id).attachment();
        let rollback = AgentPublication::<u8, u16>::UpdateRollback(attachment, id).attachment();
        assert(parked.is_none() && revived == Some(attachment) && target == Some(attachment) && rollback == Some(attachment)); // checks publication_attachment_rule with retained_revive_agents_client::check_publication_attachment in retained_revive_agents::retained_publication_preserves_effect_and_attachment
    }
}
