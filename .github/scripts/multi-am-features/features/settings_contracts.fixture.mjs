import {createHash} from 'node:crypto';
import {AdminMatrix, ADMIN_PERMISSIONS} from './admin_matrix.mjs';
import {RESET_SETTINGS} from './settings_contracts.mjs';

export function settingsFixture(faults = {}) {
  const settings = structuredClone(RESET_SETTINGS);
  settings.retention.agent_log_days = 12;
  settings.triggers.enabled = true;
  settings.marketplace.enabled = false;
  let state = {revision: 5, settings}, sequence = 0;
  const original = structuredClone(state), audit = [], requests = [], rows = [], failures = [];
  const error = new Error('api_status_503');
  const actor = 'synthetic-settings-operator';
  const reference = 'actor-' + createHash('sha256').update('cma:operator-activity:actor:v1\0' + actor)
    .digest('hex').slice(0, 16);
  const fixture = {scope: 'LOCAL_DISPOSABLE_TWO_AM', source: 'a'.repeat(40), manifest: 'sha256:' + 'b'.repeat(64),
    database_disposable: true, single_matrix_writer: true, ordinary_user_has_admin: false,
    am_origins: {a: 'http://127.0.0.1:10001', b: 'http://127.0.0.1:10002'}, admin_permissions: ADMIN_PERMISSIONS};
  const matrix = new AdminMatrix({fixture, record: row => rows.push(row),
    onFailure: (stage, failure) => failures.push({stage, error: failure}),
    request: async (role, am, method, route, {body}) => {
      const requestId = 'settings-request-' + ++sequence;
      requests.push({role, am, method, route, body: structuredClone(body), requestId});
      const response = (body, status = 200) => ({status, body: structuredClone(body), timing: {am, request_id: requestId}});
      if (role === 'user') return response(faults.discloseDenial ? {items: audit} : {code: 'not_an_operator'}, 403);
      if (route.startsWith('/api/v1/admin/activity')) {
        const items = structuredClone(faults.missingAudit ? [] : audit);
        if (faults.duplicateAudit && items.length) items.push(structuredClone(items[0]));
        for (const row of items) {
          if (faults.auditRevision) row.detail.revision = '999';
          if (faults.auditActor) row.actor = 'foreign-actor';
          if (faults.auditOutcome) row.outcome.status = 'failed';
          if (faults.auditRequest) row.request_id = 'another-request';
          if (faults.peerAudit && am === 'b') row.at = '2026-01-02T00:00:00Z';
        }
        if (route.endsWith('&view=summary') && !faults.summaryDetail) for (const row of items) delete row.detail;
        return response({items, next: null});
      }
      if (method === 'GET') return response(faults.stalePeer && am === 'b' ? original : state);
      if (method === 'PATCH' && (Object.keys(body).length === 1 || body.unknown_section)) {
        if (faults.invalidChanged) state.settings.marketplace.enabled = true;
        return response({code: faults.untypedInvalid ? 'wrong_code' : 'invalid_request'}, 422);
      }
      if (body.expected_revision !== state.revision) {
        if (route.endsWith('/reset') && faults.resetStaleChanged) state.settings.retention.agent_log_days = 1;
        if (route.endsWith('/reset') && faults.untypedResetStale) return response({code: 'wrong_code'}, 409);
        if (faults.staleChanged) state.settings.triggers.enabled = false;
        return response({code: faults.untypedStale ? 'wrong_code' : 'settings_conflict'}, 409);
      }
      const reset = route.endsWith('/reset');
      if ((faults.patchBefore && method === 'PATCH') || (faults.resetBefore && reset)) throw error;
      if (method === 'PUT' && faults.restoreFails) throw new Error('restore_failed');
      const next = reset ? structuredClone(RESET_SETTINGS) : method === 'PUT' ? body.settings
        : {...structuredClone(state.settings), retention: body.retention};
      if (method === 'PATCH' && faults.omittedChanged) next.marketplace.enabled = true;
      if (reset && faults.resetWrong) next.retention.agent_log_days = 44;
      state = {revision: state.revision + 1, settings: structuredClone(next),
        setting_changes: {agent_log_retention: {revision: state.revision + 1, actor_reference: reference}}};
      audit.push({id: 'audit-' + sequence, at: '2026-01-01T00:00:00Z', actor, actor_reference: reference,
        action: 'configure', target: {kind: 'resource', id: 'platform_settings'}, outcome: {status: 'succeeded'},
        request_id: requestId, detail: {request_id: requestId, setting: 'platform_settings', revision: String(state.revision)}});
      if ((faults.patchAfter && method === 'PATCH') || (faults.resetAfter && reset)) {
        if (faults.foreignValue) state.settings.retention.agent_log_days = 400;
        throw error;
      }
      return response(state);
    }});
  return {matrix, requests, rows, failures, original, state: () => structuredClone(state), error};
}
