import {createHash} from 'node:crypto';
import {isDeepStrictEqual as equal} from 'node:util';
import {check, other} from '../cma/core.mjs';

// Public projection of PlatformSettings::default(), pinned independently by the
// source contract. Never infer reset expectations from the reset response itself.
export const RESET_SETTINGS = {
  model_budget: {enabled: false, owners: []},
  usage_reporting: {measured_visible: false},
  defaults: {
    sandbox_profile: {id: 'sbp_default_v2', revision: 1},
    workspace_profile: {id: 'wkp_default_v2', revision: 1},
    agent_profile: {id: 'agp_default_v2', revision: 1},
  },
  inactivity: {auto_pause_enabled: false, pause_after_seconds: 900, grace_started_at: null},
  retention: {agent_log_days: 90},
  limits: {max_sandboxes_per_user: 10, visitor_max_sandboxes: 1, visitor_max_launches_per_day: 5},
  triggers: {enabled: false, orchestration_paused: false},
  marketplace: {enabled: true},
};
const path = '/api/v1/admin/settings';
const auditPath = '/api/v1/admin/activity?action=configure&limit=200';
const revision = value => Number.isSafeInteger(value) && value >= 0;
const actorReference = actor => 'actor-' + createHash('sha256')
  .update('cma:operator-activity:actor:v1\0' + actor).digest('hex').slice(0, 16);

async function auditReceipt(matrix, receipt, request) {
  check(typeof request.request_id === 'string' && request.request_id.length > 0,
    'settings_audit_request_identity_missing');
  const change = receipt.setting_changes?.agent_log_retention;
  check(change?.revision === receipt.revision && typeof change.actor_reference === 'string',
    'settings_audit_change_identity_missing');
  const witnesses = [];
  for (const am of ['a', 'b']) {
    const full = await matrix.call(am, 'GET', auditPath);
    check(Array.isArray(full?.items), 'settings_audit_list_missing');
    const matches = full.items.filter(row => row.action === 'configure'
      && row.target?.kind === 'resource' && row.target.id === 'platform_settings'
      && row.request_id === request.request_id);
    check(matches.length === 1, 'settings_audit_missing_or_duplicated');
    const [row] = matches;
    check(typeof row.id === 'string' && row.id.length > 0 && typeof row.actor === 'string'
      && actorReference(row.actor) === change.actor_reference && row.actor_reference === change.actor_reference
      && row.outcome?.status === 'succeeded' && Number.isFinite(Date.parse(row.at))
      && row.detail?.revision === String(receipt.revision) && row.detail.setting === 'platform_settings'
      && row.detail.request_id === request.request_id, 'settings_audit_receipt_mismatch');
    const summary = await matrix.call(am, 'GET', auditPath + '&view=summary');
    check(Array.isArray(summary?.items), 'settings_audit_summary_missing');
    const projected = summary.items.filter(item => item.id === row.id);
    check(projected.length === 1 && !Object.hasOwn(projected[0], 'detail')
      && ['action', 'target', 'actor', 'outcome', 'request_id'].every(key => equal(projected[0][key], row[key])),
    'settings_audit_summary_not_distinct');
    witnesses.push(row);
  }
  check(equal(witnesses[0], witnesses[1]), 'settings_audit_peer_mismatch');
  // These safe correlations remain in the existing private request journal.
  request.settings_revision = receipt.revision;
  request.audit_record_sha256 = createHash('sha256').update(witnesses[0].id).digest('hex');
}

export async function settingsContracts(matrix, iteration) {
  const am = iteration % 2 ? 'a' : 'b', peer = other(am);
  await matrix.runCase('settings_patch_reset', iteration, async () => {
    const before = await matrix.call(am, 'GET', path);
    check(revision(before?.revision) && revision(before.settings?.retention?.agent_log_days)
      && before.settings.inactivity?.auto_pause_enabled === false, 'settings_contract_fixture_invalid');
    const sameState = (seen, expected, code) => check(seen?.revision === expected.revision
      && equal(seen.settings, expected.settings), code);
    sameState(await matrix.call(peer, 'GET', path), before, 'settings_contract_initial_peer_mismatch');
    const desired = {...structuredClone(before.settings),
      retention: {agent_log_days: before.settings.retention.agent_log_days === 91 ? 92 : 91}};
    await matrix.withRestoration(async () => {
      for (const target of ['a', 'b']) {
        for (const extra of [{}, {unknown_section: {enabled: true}}]) {
          const refused = await matrix.call(target, 'PATCH', path, {expected_revision: before.revision, ...extra}, [422]);
          check(refused?.code === 'invalid_request', 'settings_contract_invalid_patch_untyped');
          sameState(await matrix.call(other(target), 'GET', path), before, 'settings_contract_invalid_patch_changed_state');
        }
        for (const route of [auditPath, auditPath + '&view=summary']) {
          const refused = await matrix.call(target, 'GET', route, undefined, [403], 'user');
          check(refused && !Object.hasOwn(refused, 'items') && !Object.hasOwn(refused, 'detail'),
            'settings_audit_denial_disclosed_data');
        }
      }
      const changed = await matrix.call(am, 'PATCH', path,
        {expected_revision: before.revision, retention: desired.retention});
      const patchRequest = matrix.current.requests.at(-1);
      check(changed?.revision === before.revision + 1 && equal(changed.settings, desired),
        'settings_contract_patch_changed_omitted_sections');
      sameState(await matrix.call(peer, 'GET', path), changed, 'settings_contract_patch_peer_mismatch');
      await auditReceipt(matrix, changed, patchRequest);
      for (const target of ['a', 'b']) {
        const stale = await matrix.call(target, 'PATCH', path,
          {expected_revision: before.revision, retention: before.settings.retention}, [409]);
        check(stale?.code === 'settings_conflict', 'settings_contract_stale_patch_untyped');
        sameState(await matrix.call(other(target), 'GET', path), changed, 'settings_contract_stale_patch_changed_state');
      }
      const reset = await matrix.call(peer, 'POST', path + '/reset', {expected_revision: changed.revision});
      const resetRequest = matrix.current.requests.at(-1);
      check(reset?.revision === changed.revision + 1 && equal(reset.settings, RESET_SETTINGS),
        'settings_contract_reset_not_defaults');
      sameState(await matrix.call(am, 'GET', path), reset, 'settings_contract_reset_peer_mismatch');
      await auditReceipt(matrix, reset, resetRequest);
      // A deliberate stale command after a confirmed reset tests CAS refusal;
      // an uncertain reset exits above and is never submitted again.
      const staleReset = await matrix.call(am, 'POST', path + '/reset', {expected_revision: changed.revision}, [409]);
      check(staleReset?.code === 'settings_conflict', 'settings_contract_stale_reset_untyped');
      sameState(await matrix.call(peer, 'GET', path), reset, 'settings_contract_stale_reset_changed_state');
    }, async () => {
      const current = await matrix.call(peer, 'GET', path);
      check(revision(current?.revision), 'settings_contract_restore_revision_missing');
      if (!equal(current.settings, before.settings)) {
        check(equal(current.settings, desired) || equal(current.settings, RESET_SETTINGS),
          'settings_contract_restore_foreign_value');
        const restored = await matrix.call(peer, 'PUT', path,
          {expected_revision: current.revision, settings: before.settings});
        check(restored?.revision === current.revision + 1 && equal(restored.settings, before.settings),
          'settings_contract_restore_unconfirmed');
      }
      for (const target of ['a', 'b']) {
        check(equal((await matrix.call(target, 'GET', path)).settings, before.settings),
          'settings_contract_restore_peer_mismatch');
      }
    });
  });
}
