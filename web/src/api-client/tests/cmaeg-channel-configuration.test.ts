// @vitest-environment node
import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import {
  Cmaeg,
  type ChannelConfigurationView,
  type ChannelConfigurationViewOptions,
} from '../index.js';
import { ChannelConfigurationViewSchema } from '../cmaeg/types.js';

const fixtures = JSON.parse(
  readFileSync(
    new URL('../../../../api/crates/cmaeg/tests/fixtures/sdk-contract.json', import.meta.url),
    'utf8',
  ),
) as { ChannelConfigurationView: unknown[] };

it('reads the configuration view under the selected owner with an opaque channel ID', async () => {
  const example = fixtures.ChannelConfigurationView[0];
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValueOnce(Response.json(example));
  const client = new Cmaeg({
    baseUrl: 'https://gateway.example',
    credential: () => 'fixture',
    fetch,
  });
  const options: ChannelConfigurationViewOptions = { owner: 'organization-fixture' };
  const view: ChannelConfigurationView = await client.getChannelConfigurationView('a/+?', options);
  expect(view).toEqual(example);
  expect(view.profile_revision.current_revision).toBeUndefined();
  const [url, request] = fetch.mock.calls[0]!;
  expect(url).toBe('https://gateway.example/v1/channels/a%2F%2B%3F/configuration-view');
  expect(request?.method).toBe('GET');
  expect(request?.body).toBeUndefined();
  const headers = new Headers(request?.headers);
  expect(headers.get('authorization')).toBe('Bearer fixture');
  expect(headers.get('x-cmaeg-owner')).toBe('organization-fixture');
});

it.each([
  [401, 'not_authenticated'],
  [404, 'channel_not_found'],
  [409, 'conflict'],
])('preserves a %s configuration view refusal', async (status, code) => {
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValueOnce(
    Response.json(
      { status, code, title: code, type: 'about:blank' },
      {
        status,
        headers: { 'content-type': 'application/problem+json' },
      },
    ),
  );
  const client = new Cmaeg({
    baseUrl: 'https://gateway.example',
    credential: () => 'fixture',
    fetch,
  });
  await expect(client.getChannelConfigurationView('fixture')).rejects.toMatchObject({
    status,
    code,
  });
});

it('preserves revision metadata when the server returns retained history', () => {
  const example = ChannelConfigurationViewSchema(fixtures.ChannelConfigurationView[0]);
  const profile = {
    ...example.profile_revision,
    availability: 'ready',
    reason_code: 'profile_revision_ready',
    restrictions: [],
    editable_fields: ['/model'],
    current_revision: 2,
    baseline_complete: true,
  };
  expect(ChannelConfigurationViewSchema({ ...example, profile_revision: profile })).toEqual({
    ...example,
    profile_revision: profile,
  });
});

it.each(['future_state', undefined])('uses conservative defaults for view states %s', (state) => {
  const example = ChannelConfigurationViewSchema(fixtures.ChannelConfigurationView[0]);
  const source = example.sources[0]!;
  const parsed = ChannelConfigurationViewSchema({
    ...example,
    sources: [
      {
        ...source,
        identity_verification: state,
        management: { authority: state, can_edit: true, reason_code: state },
        sync: { status: state },
        effectivity: { status: state },
      },
    ],
    profile_revision: {
      ...example.profile_revision,
      scope: state,
      availability: 'ready',
      editable_fields: ['/model'],
      reason_code: state,
    },
  });
  expect(parsed.channel_version).toBe(example.channel_version);
  expect(parsed.sources[0]).toEqual({
    ...source,
    identity_verification: 'unknown',
    management: { authority: 'unknown', can_edit: false, reason_code: state ?? 'unknown' },
    sync: { status: 'unknown' },
    effectivity: { status: 'unconfirmed' },
  });
  expect(parsed.profile_revision).toMatchObject({
    scope: 'unknown',
    availability: 'unknown',
    editable_fields: [],
    reason_code: state ?? 'unknown',
  });
});

it('drops publication fields for an unknown availability while retaining a known scope', () => {
  const example = ChannelConfigurationViewSchema(fixtures.ChannelConfigurationView[0]);
  const profile = {
    ...example.profile_revision,
    availability: 'future_state',
    editable_fields: ['/model'],
  };
  expect(
    ChannelConfigurationViewSchema({ ...example, profile_revision: profile }).profile_revision,
  ).toMatchObject({ scope: profile.scope, availability: 'unknown', editable_fields: [] });
});

it('rejects a malformed editability boolean', () => {
  const example = ChannelConfigurationViewSchema(fixtures.ChannelConfigurationView[0]);
  const source = example.sources[0]!;
  expect(() =>
    ChannelConfigurationViewSchema({
      ...example,
      sources: [{ ...source, management: { ...source.management, can_edit: 'true' } }],
    }),
  ).toThrow(/can_edit/);
});
