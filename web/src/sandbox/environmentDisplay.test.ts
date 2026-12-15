import { expect, it } from 'vitest';
import { sandboxFixture } from '../test/hierarchy';
import {
  environmentFailureGuidance,
  environmentMetadata,
  environmentName,
  environmentRepositoryVersionStatus,
  environmentRuntimeRelease,
  environmentSandboxRelease,
  environmentVersion,
} from './environmentDisplay';

it.each([
  'agent-0123456789abcdef0123456789abcdef',
  '0123456789abcdef0123456789abcdef',
  '0123456789abcdef01234567',
  '01234567-89ab-cdef-0123-456789abcdef',
  'chrono-llm-public',
  'ornn-api',
  'authority/key/body',
  'cma.agent.live_gap',
  'agent-events-v2',
  'Preference-Applied',
  'RAW_ERROR_SENTINEL',
])('drops internal data at the presentation boundary (%#)', (value) => {
  expect(environmentName(value, 'sandbox-identity')).toBe('Environment');
  expect(environmentMetadata(value, 'Details unavailable')).toBe('Details unavailable');
  expect(environmentVersion(value)).toBe('Not reported');
});

it('preserves human names and selected runtime versions', () => {
  expect(environmentName('Équipe West', 'sandbox-identity')).toBe('Équipe West');
  expect(environmentVersion('runtime:stable')).toBe('runtime:stable');
  expect(environmentVersion('sha256:runtime')).toBe('Not reported');
});

it('keeps runtime image locations in the technical disclosure', () => {
  expect(environmentRuntimeRelease('v0.14.2')).toBe('v0.14.2');
  expect(environmentRuntimeRelease('registry.example/runtime:old')).toBe('Not reported');
});

it('uses a reported software release from older Sandbox responses', () => {
  expect(environmentSandboxRelease({ ...sandboxFixture(), runtimeVersion: 'v0.14.1' })).toBe(
    'v0.14.1',
  );
});

it.each([
  [true, 'v0.14.2', 'v0.14.2'],
  [undefined, 'v0.14.2', 'v0.14.2'],
  [false, 'v0.14.2', 'Not reported'],
  [undefined, null, 'Not reported'],
] as const)(
  'projects the current release with confirmation %s and version %s',
  (currentVersionConfirmed, currentVersion, expected) => {
    expect(
      environmentSandboxRelease({
        ...sandboxFixture(),
        runtimeVersion: 'v0.14.1',
        runtimeUpdate: {
          currentVersion,
          currentVersionConfirmed,
          latestVersion: 'v0.14.3',
          updateAvailable: true,
          canUpdate: false,
          state: 'available',
          preservesHome: true,
        },
      }),
    ).toBe(expected);
  },
);

it('projects arbitrary failure prose to the fixed recovery guidance', () => {
  expect(environmentFailureGuidance('Ask the host operator to inspect the original payload.')).toBe(
    'Review the environment details for the next step.',
  );
});

it('projects a source or checkout reference to fixed version status', () => {
  for (const length of [40, 64])
    expect(environmentRepositoryVersionStatus('a'.repeat(length))).toBe('Version ready');
  expect(environmentRepositoryVersionStatus(undefined)).toBe('Not prepared yet');
  expect(environmentRepositoryVersionStatus('a'.repeat(32))).toBe('Version unavailable');
});
