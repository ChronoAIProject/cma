import type { Channel } from '../channelTypes';
import { fixtureProfile } from './model.fixtures';

export function savedChannelFixture(): Channel {
  return {
    channel_id: 'channel_fixture',
    record_id: 'record_fixture',
    version: 7,
    provider: { slug: 'cma', level: 'l3' },
    definition: {
      schema_version: 1,
      name: 'Existing channel',
      record_id: 'server_record',
      owner: { kind: 'human', subject: 'owner' },
      created_at: 'server_time',
      version: 7,
      creation: { ready: true },
      profile_digest: 'digest',
      secrets: { agent_key_hash: 'hash' },
      profile: { ...fixtureProfile('owner'), future_profile: { retained: true } },
      provider: {
        slug: 'cma',
        binding_id: 'binding_original',
        level: 'l3',
        target: { type: 'existing_agent', agent_id: 'agt_retained' },
      },
      sources: [
        {
          type: 'nyxid_relay',
          platform: 'discord',
          issuer: 'https://nyxid.example.test',
          key_id: 'key',
          jwks_url: 'https://nyxid.example.test/jwks',
          route_ids: ['route_one'],
          bot_id: '123',
          trust_normalized: true,
          admission: { type: 'all' },
          future_source: { retained: true },
        },
        { type: 'telegram', bot_id: '456', admission: { type: 'all' } },
      ],
      partition: { version: 1, key: 'conversation_and_sender', future_partition: 'keep' },
      reply: { auto_final: true, ack_after_ms: 1500, sinks: [{ type: 'source' }] },
      future_channel: { keep: 'exact' },
      routing: {
        version: 1,
        default_consumer: { name: 'default' },
        consumers: [
          {
            id: 'reviewer',
            name: 'reviewer',
            label: 'Review',
            profile: fixtureProfile('owner'),
            profile_digest: 'digest',
            provider: { slug: 'cma', binding_id: 'binding_reviewer' },
            agent_key_hash: 'public_hash',
            pending: false,
            created_at: 'server_time',
            future_policy: { keep: true },
          },
        ],
        default_targets: ['default'],
        rules: [],
        max_targets: 4,
        reply_label: 'auto',
      },
    },
    endpoints: {
      custom_event_url: 'https://example.test/events',
      nyxid_callback_url: 'https://example.test/callback',
    },
  };
}
