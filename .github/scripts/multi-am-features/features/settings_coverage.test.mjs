import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {coverage, loadInventory} from '../coverage.mjs';
import {RESET_SETTINGS} from './settings_contracts.mjs';

const read = path => readFile(new URL(path, import.meta.url), 'utf8');
const mappings = JSON.parse(await read('../case-mapping.json'));
const inventory = await loadInventory(new URL('../inventory/', import.meta.url).pathname);
const feature = inventory.find(row => row.id === 'ADM-051');
const source = {mappings, helper: await read('./settings_contracts.mjs'), matrix: await read('./admin_matrix.mjs'),
  suite: await read('../suite.mjs'), journey: await read('../cma/journey.mjs')};

function sourceClaims({mappings, helper, matrix, suite, journey}) {
  assert.deepEqual(mappings['ADM-051'], {cases: ['admin.settings_patch_reset'], routing: 'both',
    minimum_runs: 3, phases: ['before_restart', 'after_restart']});
  assert.deepEqual(mappings['ADM-071'].cases, ['admin.activity_full', 'admin.settings_patch_reset']);
  assert.match(mappings['ADM-071'].blocked, /delete audit receipts remain incomplete/);
  assert.match(matrix, /await settingsContracts\(this, iteration\)/);
  assert.match(matrix, /if\(groups.includes\('settings'\)\) await this.settingsCases\(i\)/);
  assert.match(suite, /await matrix.run\(\{iterations: 3, groups: \['reads', 'denials', 'settings'/);
  for (const phase of ['before_restart', 'after_restart']) {
    assert.ok(journey.includes("step('features_" + phase + "', () => featureHook("));
  }
  for (const witness of [
    "matrix.runCase('settings_patch_reset', iteration",
    "'settings_contract_patch_changed_omitted_sections'", "'settings_contract_invalid_patch_changed_state'",
    "'settings_contract_stale_patch_changed_state'", "'settings_contract_reset_not_defaults'",
    "'settings_contract_stale_reset_changed_state'", "'settings_contract_stale_reset_untyped'",
    "await auditReceipt(matrix, changed, patchRequest)", "await auditReceipt(matrix, reset, resetRequest)",
    "row.detail?.revision === String(receipt.revision)", "row.detail.request_id === request.request_id",
    "actorReference(row.actor) === change.actor_reference", "'settings_audit_summary_not_distinct'",
    "'settings_audit_denial_disclosed_data'", "'settings_audit_peer_mismatch'",
    "request.settings_revision = receipt.revision", "request.audit_record_sha256 =",
    "'settings_contract_restore_foreign_value'", "expected_revision: current.revision",
  ]) assert.ok(helper.includes(witness), 'missing settings witness: ' + witness);
}

test('settings mapping retains the original API-only acceptance steps and remaining delete gap', () => {
  assert.deepEqual(feature.steps, [
    'Patch one whole known section with expected_revision and verify omitted sections are unchanged.',
    'Reject an unknown/empty patch and a stale revision.',
    'Reset local settings using a current revision; inspect resulting settings and audit.',
  ]);
  assert.equal(feature.expected_result,
    'Patch/reset respect CAS and supported section semantics; no automatic retry of a command occurs.');
  sourceClaims(source);
});

test('reset oracle follows independently pinned platform defaults and the public projection', async () => {
  const platform = await read('../../../../api/crates/layer2-core/src/platform.rs');
  const body = await read('../../../../api/crates/layer1-public/src/rest/admin/settings/body.rs');
  const reset = await read('../../../../api/crates/layer1-public/src/rest/admin/settings.rs');
  assert.match(reset, /body.expected_revision,\s*&PlatformSettings::default\(\)/);
  for (const [kind, prefix] of [['sandbox', 'sbp'], ['workspace', 'wkp'], ['agent', 'agp']]) {
    assert.match(platform, new RegExp(`DEFAULT_${kind.toUpperCase()}_PROFILE_ID: &str = "${prefix}_default_v2"`));
    assert.deepEqual(RESET_SETTINGS.defaults[kind + '_profile'], {id: prefix + '_default_v2', revision: 1});
  }
  assert.match(platform, /DEFAULT_PROFILE_REVISION: u32 = 1/);
  for (const [type, fields] of [
    ['RetentionSettings', {checkpoint_grace_days: 7, agent_log_days: 90}],
    ['PlatformLimits', {max_sandboxes_per_user: 10, visitor_max_sandboxes: 1, visitor_max_launches_per_day: 5}],
    ['InactivitySettings', {auto_pause_enabled: false, pause_after_seconds: 900, grace_started_at: 'None'}],
  ]) {
    const section = platform.split('impl Default for ' + type + ' {')[1]?.split('\n}\n')[0];
    assert.ok(section);
    for (const [key, value] of Object.entries(fields)) assert.ok(section.includes(`${key}: ${value}`));
  }
  assert.match(platform, /impl Default for MarketplaceSettings[\s\S]*?enabled: true/);
  assert.match(body, /struct RetentionSettingsBody \{\s*agent_log_days: u32,\s*\}/);
  assert.match(body, /model_budget: Some\(value.model_budget.into\(\)\)/);
  assert.deepEqual(RESET_SETTINGS, {
    defaults: {sandbox_profile: {id: 'sbp_default_v2', revision: 1}, workspace_profile: {id: 'wkp_default_v2', revision: 1},
      agent_profile: {id: 'agp_default_v2', revision: 1}},
    model_budget: {enabled: false, owners: []}, usage_reporting: {measured_visible: false},
    inactivity: {auto_pause_enabled: false, pause_after_seconds: 900, grace_started_at: null},
    retention: {agent_log_days: 90},
    limits: {max_sandboxes_per_user: 10, visitor_max_sandboxes: 1, visitor_max_launches_per_day: 5},
    triggers: {enabled: false, orchestration_paused: false}, marketplace: {enabled: true},
  });
});

for (const [name, mutate] of [
  ['removed mapping', value => { delete value.mappings['ADM-051']; }],
  ['unrelated case', value => { value.mappings['ADM-051'].cases = ['admin.settings_read']; }],
  ['declaration only', value => { value.mappings['ADM-051'] = {status: 'COMPLETE'}; }],
  ['missing phase', value => { value.mappings['ADM-051'].phases.pop(); }],
  ['fewer iterations', value => { value.mappings['ADM-051'].minimum_runs = 1; }],
  ['unimplemented delete claim', value => { delete value.mappings['ADM-071'].blocked; }],
  ['missing runner call', value => { value.matrix = value.matrix.replace('await settingsContracts(this, iteration)', ''); }],
  ['missing reset audit', value => { value.helper = value.helper.replace('await auditReceipt(matrix, reset, resetRequest)', ''); }],
  ['missing restore fence', value => { value.helper = value.helper.replace("'settings_contract_restore_foreign_value'", "'unrelated'"); }],
]) test(`settings source negative control rejects ${name}`, () => {
  const altered = structuredClone(source);
  mutate(altered);
  assert.throws(() => sourceClaims(altered), assert.AssertionError);
});

const observations = () => ['before_restart', 'after_restart'].flatMap(phase => [1, 2, 3].map(iteration =>
  ({case: 'admin.settings_patch_reset', verdict: 'PASS', phase, iteration, ams: ['a', 'b']})));
const evaluate = rows => coverage([feature], {'ADM-051': mappings['ADM-051']}, rows);

test('settings coverage requires six distinct two-ingress executions and does not complete delete audits', () => {
  assert.equal(evaluate(observations()).verdict, 'PASS');
  assert.equal(evaluate([]).features[0].verdict, 'NOT_RUN');
  const audit = inventory.find(row => row.id === 'ADM-071');
  const result = coverage([audit], {'ADM-071': mappings['ADM-071']}, observations());
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.features[0].verdict, 'BLOCKED');
});

for (const [name, mutate] of [
  ['case', rows => rows.map(row => ({...row, case: 'unrelated'}))],
  ['ingress', rows => rows.map(row => ({...row, ams: ['a']}))],
  ['phase', rows => rows.filter(row => row.phase === 'before_restart')],
  ['distinct iterations', rows => rows.map(row => ({...row, iteration: 1}))],
  ['original failure', rows => [...rows, {...rows[0], verdict: 'FAIL'}]],
]) test(`settings result negative control rejects missing ${name}`, () => {
  const result = evaluate(mutate(observations()));
  assert.equal(result.verdict, 'FAIL');
  assert.equal(result.features[0].verdict, name === 'case' ? 'NOT_RUN' : 'FAIL');
});
