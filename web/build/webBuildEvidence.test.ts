import { expect, it } from 'vitest';
import { buildIdentity } from './identity';
import { compileWebBuildManifest } from './webBuildEvidence';

const recovery = {
  CHRONO_WEB_INPUT_REFUSAL_RECOVERY_ENABLED: undefined,
  CHRONO_WEB_REPLICA_RECOVERY_ENABLED: 'true',
};

it('records the exact build identity and reports winning inputs and defaults', () => {
  const identity = buildIdentity({
    CHRONO_BUILD_ARTIFACT: 'promotable',
    CHRONO_BUILD: 'v1.2.3',
    CHRONO_BUILD_SHA: 'a'.repeat(40),
  });
  const manifest = compileWebBuildManifest(
    identity,
    {
      VITE_SAVED_DOCUMENT_EXPORT_ENABLED: 'true',
      VITE_VISITOR_ALLOWANCE_GUIDANCE_ENABLED: 'false',
    },
    recovery,
  );
  expect(manifest.identity).toEqual(identity);
  expect(manifest.registryVersion).toBeGreaterThanOrEqual(1);
  expect(manifest.promotionEligible).toBe(true);
  expect(manifest.settings).toEqual(
    expect.arrayContaining([
      {
        key: 'VITE_WEB_BUILD_CONFIGURATION_ENABLED',
        value: false,
        defaultValue: false,
        source: 'default',
      },
      {
        key: 'VITE_SAVED_DOCUMENT_EXPORT_ENABLED',
        value: true,
        defaultValue: false,
        source: 'build-input',
      },
      {
        key: 'VITE_VISITOR_ALLOWANCE_GUIDANCE_ENABLED',
        value: false,
        defaultValue: false,
        source: 'build-input',
      },
      {
        key: 'CHRONO_WEB_REPLICA_RECOVERY_ENABLED',
        value: true,
        defaultValue: false,
        source: 'build-input',
      },
      {
        key: 'CHRONO_WEB_INPUT_REFUSAL_RECOVERY_ENABLED',
        value: false,
        defaultValue: false,
        source: 'default',
      },
    ]),
  );
});

it('excludes unregistered inputs and never echoes raw input values', () => {
  const manifest = compileWebBuildManifest(
    buildIdentity({}),
    {
      VITE_TEST_UNREGISTERED: 'test-unregistered-value',
      VITE_SAVED_DOCUMENT_EXPORT_ENABLED: 'test-invalid-value',
    },
    recovery,
  );
  expect(manifest.promotionEligible).toBe(false);
  expect(manifest.settings).toContainEqual({
    key: 'VITE_SAVED_DOCUMENT_EXPORT_ENABLED',
    value: false,
    defaultValue: false,
    source: 'build-input',
  });
  expect(JSON.stringify(manifest)).not.toMatch(
    /VITE_TEST_UNREGISTERED|test-unregistered-value|test-invalid-value/,
  );
});
