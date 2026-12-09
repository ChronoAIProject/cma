// @vitest-environment node

import { expect, it } from 'vitest';
import {
  channelProfile,
  newDigest,
  revisionRequest,
} from '../../build/fixtures/channelProfileRevision';
import { eventWorkerProfileDigest } from './eventWorkerProfileDigest';

// Expected values come from deserializing the wire JSON and calling EventWorkerProfile::digest.
it('matches the publication profile and the server defaults', async () => {
  expect(await eventWorkerProfileDigest(revisionRequest.profile)).toBe(newDigest);
  expect(
    await eventWorkerProfileDigest({
      ...channelProfile,
      permission: { action_mode: 'guarded' },
      context: {},
    }),
  ).toBe('sha256:6147bbc03e751dfab6336894e5cc6c6972b2e7fcd62dba9617faa0751a775295');
});

it('omits null optionals and keeps skill versions when provided', async () => {
  const profile = {
    ...channelProfile,
    context: { skills: [{ id: 'sample', source: 'ornn' as const, version: null }] },
    environment: null,
  };
  const digest = await eventWorkerProfileDigest(profile);
  expect(digest).toBe('sha256:3006203cbed497ed750908829497c54f3ce51ad1bebfc3a5d4cb563691706fc6');
  expect(
    await eventWorkerProfileDigest({
      ...profile,
      environment: undefined,
      context: { skills: [{ id: 'sample', source: 'ornn' }] },
    }),
  ).toBe(digest);
  expect(
    await eventWorkerProfileDigest({
      ...profile,
      context: { skills: [{ id: 'sample', source: 'ornn', version: '1' }] },
    }),
  ).not.toBe(digest);
});

it('matches the gateway ordering and serialization of nested environment JSON', async () => {
  const profile = {
    ...channelProfile,
    queue_lifetime_seconds: 600,
    metadata: { ...channelProfile.metadata, description: 'Café 🧭' },
    permission: { ...channelProfile.permission, service_scope: ['b', 'a'] },
    context: {
      system_prompt: '输入\n\t\u2028',
      skills: [{ id: 'sample', source: 'ornn' as const, version: 'v2' }],
    },
    environment: {
      session_affinity: 'conversation',
      '2': false,
      '10': [null, { nested: true }],
      '\uE000': 'bmp',
      '\u{10000}': 'astral',
      numbers: [1e-6, 1e30, 5e-324, 0.28673995713450623, -1e19, 1e20],
    },
  };
  const digest = await eventWorkerProfileDigest(profile);
  expect(digest).toBe('sha256:de2c712079f383c168e3801983a58efa585e06bce4067ec09344bb97155fdc45');
  expect(
    await eventWorkerProfileDigest({
      ...profile,
      permission: { ...profile.permission, service_scope: ['a', 'b'] },
    }),
  ).not.toBe(digest);
});

it('refuses text the gateway cannot decode', async () => {
  await expect(
    eventWorkerProfileDigest({
      ...channelProfile,
      context: { system_prompt: '\ud800' },
    }),
  ).rejects.toThrow('invalid Unicode');
});
