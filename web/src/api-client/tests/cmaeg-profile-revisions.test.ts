// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import type { RevisionRequest } from '../cmaeg/types.js';
import { ApiError, Cmaeg } from '../index.js';

const baseUrl = 'https://gateway.example';
const channelId = 'fixture/channel';
const revisionUrl = baseUrl + '/v1/channels/fixture%2Fchannel/profile-revisions';
const request: RevisionRequest = {
  expected_version: 3,
  profile: {
    schema_version: 1,
    metadata: {
      name: 'Fixture profile',
      owner: { kind: 'human', subject: 'fixture-owner' },
      provider: 'cma_codex',
    },
    context: {
      system_prompt: 'Revised instructions',
      skills: [{ source: 'ornn', id: 'fixture-skill', version: '2.0.0' }],
    },
    model: {
      access: 'managed',
      api_type: 'responses',
      model: 'fixture-model',
      service: 'fixture-service',
      thinking_effort: 'low',
    },
    permission: { action_mode: 'guarded', service_scope: ['fixture-service'] },
    environment: { workspace: { type: 'directory', name: 'fixture-workspace' } },
  },
  agent_key: 'synthetic-fixture',
};

const baseline = {
  channel_id: channelId,
  version: 3,
  profile_revision: 1,
  profile_digest: 'fixture-profile-v1',
  baseline_complete: true,
};

describe('owner channel profile revision actions', () => {
  it('baselines and explicitly publishes the new profile with the exact version and owner', async () => {
    const published = {
      ...baseline,
      version: 5,
      profile_revision: 2,
      profile_digest: 'fixture-profile-v2',
    };
    const fetch = vi
      .fn<typeof globalThis.fetch>()
      .mockImplementationOnce(async () => Response.json(baseline))
      .mockImplementationOnce(async () => Response.json(published));
    const client = new Cmaeg({ baseUrl, fetch });
    const options = { owner: 'fixture-organization' };
    const ready = await client.baselineChannelProfileRevisions(
      channelId,
      { expected_version: 1 },
      options,
    );
    expect(ready).toEqual(baseline);
    await expect(
      client.publishChannelProfileRevision(
        channelId,
        {
          ...request,
          expected_version: ready.version,
        },
        options,
      ),
    ).resolves.toEqual(published);

    expect(fetch).toHaveBeenCalledTimes(2);
    const [baselineUrl, baselineOptions] = fetch.mock.calls[0]!;
    expect(baselineUrl).toBe(revisionUrl + '/baseline');
    expect(baselineOptions?.method).toBe('POST');
    expect(JSON.parse(String(baselineOptions?.body))).toEqual({ expected_version: 1 });
    const [publishUrl, publishOptions] = fetch.mock.calls[1]!;
    expect(publishUrl).toBe(revisionUrl);
    expect(publishOptions?.method).toBe('PUT');
    expect(JSON.parse(String(publishOptions?.body))).toEqual(request);
    for (const [, options] of fetch.mock.calls) {
      expect(new Headers(options?.headers).get('X-CMAEG-Owner')).toBe('fixture-organization');
    }
  });

  it.each([
    [400, 'invalid_request', 'profile revision writes are disabled'],
    [409, 'conflict', 'channel version changed'],
    [503, 'provider_unavailable', 'provider unavailable'],
  ])(
    'returns a publication refusal with status %s after one request',
    async (status, code, detail) => {
      const fetch = vi
        .fn<typeof globalThis.fetch>()
        .mockImplementation(async () =>
          Response.json({ title: 'Publication refused', status, code, detail }, { status }),
        );
      const client = new Cmaeg({ baseUrl, fetch });
      await expect(client.publishChannelProfileRevision(channelId, request)).rejects.toEqual(
        expect.objectContaining({ name: 'ApiError', status, code, message: detail }),
      );
      expect(fetch).toHaveBeenCalledTimes(1);
      expect(fetch.mock.calls[0]?.[0]).toBe(revisionUrl);
    },
  );

  it('preserves the ordinary update conflict without attempting publication', async () => {
    const fetch = vi
      .fn<typeof globalThis.fetch>()
      .mockImplementation(async () =>
        Response.json(
          { title: 'Ordinary update refused', status: 409, code: 'provider_rejected' },
          { status: 409 },
        ),
      );
    const client = new Cmaeg({ baseUrl, fetch });
    await expect(
      client.updateChannel(channelId, {
        schema_version: 1,
        expected_version: request.expected_version,
        name: 'Fixture channel',
        profile: request.profile,
        provider: { slug: 'cma_codex' },
        sources: [],
        partition: { version: 1, key: 'conversation' },
        reply: { auto_final: false, ack_after_ms: 0, sinks: [] },
      }),
    ).rejects.toBeInstanceOf(ApiError);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls[0]?.[0]).toBe(baseUrl + '/v1/channels/fixture%2Fchannel');
  });
});
