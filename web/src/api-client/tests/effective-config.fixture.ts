import type { EffectiveConfigService } from '../index.js';

export function configSnapshot(service: EffectiveConfigService = 'event-gateway') {
  return {
    schema_version: 1,
    service,
    captured_at: '2026-12-01T00:00:00Z',
    registry_hash: `sha256:${'a'.repeat(64)}`,
    effective_hash: `sha256:${'b'.repeat(64)}`,
    fingerprint: `sha256:${'c'.repeat(64)}`,
    hash_complete: true,
    settings: [
      {
        name: 'EXAMPLE_FLAG',
        kind: 'bool',
        state: 'effective',
        source: 'default',
        redacted: false,
        value: false,
      },
      {
        name: 'EXAMPLE_LIMIT',
        kind: 'integer',
        state: 'effective',
        source: 'standalone_override',
        redacted: false,
        value: '9007199254740993',
      },
      {
        name: 'EXAMPLE_TOKEN',
        kind: 'secret',
        state: 'effective',
        source: 'env',
        redacted: true,
        value: '[REDACTED]',
      },
    ],
    effects: [],
  };
}
