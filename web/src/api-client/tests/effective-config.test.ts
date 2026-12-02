import { describe, expect, it, vi } from 'vitest';
import { createClient, ProtocolError } from '../index.js';
import { parseEffectiveConfig } from '../admin/effective-config.js';
import { configSnapshot } from './effective-config.fixture.js';

describe('startup configuration client', () => {
  it.each([
    ['agent-manager', '/api/v1/admin/effective-config'],
    ['event-gateway', '/api/event-gateway/v1/admin/effective-config'],
  ] as const)(
    'reads %s using the existing browser route without caching',
    async (service, path) => {
      const body = configSnapshot(service);
      const fetch = vi.fn(async () => Response.json(body));
      const result = await createClient({ fetch }).admin.readEffectiveConfig(service);
      expect(fetch).toHaveBeenCalledWith(
        path,
        expect.objectContaining({
          method: 'GET',
          credentials: 'include',
          cache: 'no-store',
          redirect: 'error',
        }),
      );
      expect(result.settings).toEqual(body.settings);
    },
  );

  it.each(['agent-manager', 'event-gateway'] as const)(
    'preserves the %s startup projection when runtime readback is enabled',
    (service) => {
      const startup = configSnapshot(service);
      const readback = {
        catalog_version: 1,
        catalog_digest: `sha256:${'d'.repeat(64)}`,
        process_instance: '00000000-0000-4000-8000-000000000001',
        startup_snapshot_id: '00000000-0000-4000-8000-000000000002',
        observed_at: startup.captured_at,
        process_uptime_ms: 60_000,
        deployment: { generation: null, binding: 'unknown' },
        startup: {
          digest: startup.effective_hash,
          captured_at: startup.captured_at,
          coverage: { unresolved_public: [], errors: [] },
        },
        runtime: {
          source: 'platform',
          version: {
            epoch: '00000000-0000-4000-8000-000000000003',
            revision: '2',
            document_schema_version: 1,
            registry_version: 1,
            defaults_hash: 'e'.repeat(64),
          },
          freshness: 'stale',
          source_age_ms: 31_000,
          observed_at: startup.captured_at,
          effective_digest: `sha256:${'f'.repeat(64)}`,
          values: [
            {
              key:
                service === 'event-gateway'
                  ? 'CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED'
                  : 'CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED',
              value: true,
              source: 'platform',
              decision: service === 'event-gateway' ? 'denied' : 'not_applicable',
            },
          ],
        },
        coverage: { complete_for_keys: [], unknown_keys: [], reason_codes: ['runtime_keys_only'] },
      };
      const extended = { ...startup, readback_v1: readback };
      expect(parseEffectiveConfig(extended, service)).toEqual(
        parseEffectiveConfig(startup, service),
      );
      expect(() =>
        parseEffectiveConfig(
          { ...extended, settings: [{ ...startup.settings[0], source: 'platform' }] },
          service,
        ),
      ).toThrow(ProtocolError);
    },
  );

  it.each([401, 403, 404, 503])('preserves HTTP %s for the caller', async (status) => {
    const fetch = vi.fn(async () =>
      Response.json({ status, detail: 'Snapshot request refused' }, { status }),
    );
    await expect(
      createClient({ fetch }).admin.readEffectiveConfig('agent-manager'),
    ).rejects.toMatchObject({ status });
  });

  it.each([401, 403, 404])('preserves a bare upstream HTTP %s response', async (status) => {
    const fetch = vi.fn(async () => new Response(null, { status }));
    await expect(
      createClient({ fetch }).admin.readEffectiveConfig('agent-manager'),
    ).rejects.toMatchObject({ status });
  });

  it('projects a fixed mask even when a protected row carries unexpected data', () => {
    const body = configSnapshot();
    const fixture = 'synthetic sentinel';
    body.settings[2] = { ...body.settings[2]!, redacted: false, value: fixture };
    body.settings.push({
      ...body.settings[1]!,
      name: 'EXAMPLE_PROJECTION',
      redacted: true,
      value: fixture,
    });
    const snapshot = parseEffectiveConfig(body, 'event-gateway');
    expect(snapshot.settings.slice(2).map(({ redacted, value }) => [redacted, value])).toEqual([
      [true, '[REDACTED]'],
      [true, '[REDACTED]'],
    ]);
    expect(JSON.stringify(snapshot)).not.toContain(fixture);
  });

  it('rejects invalid identity, schema and metadata', () => {
    const body = configSnapshot();
    expect(() => parseEffectiveConfig(body, 'agent-manager')).toThrow(ProtocolError);
    for (const invalid of [
      { ...body, schema_version: 2 },
      { ...body, captured_at: 'invalid' },
      { ...body, effective_hash: 'invalid' },
      { ...body, effects: [body.settings[0]] },
    ])
      expect(() => parseEffectiveConfig(invalid, 'event-gateway')).toThrow(ProtocolError);
  });

  it('rejects malformed public values and unknown sources', () => {
    const body = configSnapshot();
    for (const row of [
      { ...body.settings[0], source: null },
      { ...body.settings[0], source: 'unknown' },
      { ...body.settings[0], value: 'false' },
      { ...body.settings[0], state: 'deferred' },
      { ...body.settings[0], kind: 'http_origin', value: 'https://name:fixture@example.test' },
      { ...body.settings[0], kind: 'http_origin', value: 'https://example.test/path' },
    ])
      expect(() => parseEffectiveConfig({ ...body, settings: [row] }, 'event-gateway')).toThrow(
        ProtocolError,
      );
  });

  it('accepts deferred settings, the shared primitive representations and derived rows', () => {
    const body = configSnapshot();
    const row = body.settings[0]!;
    const settings = [
      { ...row, name: 'LATE', state: 'deferred', source: null, value: null },
      { ...row, name: 'UNSET', kind: 'optional_bool', value: null },
      { ...row, name: 'DELAY', kind: 'duration_ns', value: '1200000000' },
      { ...row, name: 'FLOAT', kind: 'f32', value: '3f800000' },
      { ...row, name: 'FLOAT64', kind: 'f64', value: '3ff0000000000000' },
      { ...row, name: 'MODE', kind: 'enum', value: 'sample-mode' },
      { ...row, name: 'ORIGIN', kind: 'http_origin', value: 'https://[::1]:443/' },
      { ...row, name: 'ORIGINS', kind: 'http_origin_list', value: ['https://example.test'] },
      { ...row, name: 'BUNDLE', kind: 'bundle', value: '[EXPANDED]' },
    ];
    const effects = [{ ...row, name: 'example.effect', via: 'derived', depends_on: ['LATE'] }];
    const snapshot = parseEffectiveConfig({ ...body, settings, effects }, 'event-gateway');
    expect(snapshot.settings).toEqual(settings);
    expect(snapshot.effects).toEqual(effects);
  });
});

describe('partial startup coverage', () => {
  it.each([false, true])('accepts incomplete AM snapshots with readback present=%s', (readback) => {
    const body = configSnapshot('agent-manager');
    const settings = [
      ...body.settings,
      {
        name: 'EXAMPLE_LATE',
        kind: 'bool',
        state: 'deferred',
        reason: 'missing_observation',
        source: null,
        redacted: false,
        value: null,
      },
      {
        name: 'EXAMPLE_PROOF',
        kind: 'secret',
        state: 'deferred',
        reason: 'missing_observation',
        source: null,
        redacted: true,
        value: '[REDACTED]',
      },
    ];
    const snapshot = parseEffectiveConfig(
      {
        ...body,
        hash_complete: false,
        settings,
        coverage: { errors: ['missing_observation'], unresolved_public: ['EXAMPLE_LATE'] },
        ...(readback ? { runtime: { state: 'unavailable' } } : {}),
      },
      'agent-manager',
    );
    expect(snapshot.hash_complete).toBe(false);
    expect(snapshot.settings.slice(-2)).toEqual([
      expect.objectContaining({ state: 'deferred', source: null, value: null }),
      expect.objectContaining({ state: 'deferred', source: null, value: '[REDACTED]' }),
    ]);
  });
});
