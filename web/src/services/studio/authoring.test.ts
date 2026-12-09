import { expect, it, vi } from 'vitest';
import { EventWorkerProfileSchema } from '@cma/client';
import { channelCapabilities } from '../../../build/fixtures/eventGateway';
import { fixtureProfile } from '../channelForm/model.fixtures';
import { prepareStudioSave, validateChannel } from './compile';
import {
  createSourceDraft,
  githubWebhook,
  sourceCatalogue,
  type StudioCapabilities,
} from './contracts/catalogue';
import { issueMessage, submissionIssue } from './fieldRegistry';
import type { EntityKey, SourceDraft } from './types';

const channel = 'fixture-channel' as EntityKey;
const producer = 'fixture-producer' as EntityKey;
const gateway = { status: 'ready', authoring: channelCapabilities.relay_authoring } as const;
const capabilities: StudioCapabilities = {
  gateway,
  github: {
    status: 'supported',
    apps: [
      {
        app_ref: 'fixture-app',
        display_name: 'Test App',
        status: 'verified',
        webhookCredentialPresent: true,
        webhook_url: 'https://example.test/incoming',
        installations: [{ id: 7, status: 'active', repositories: [13, 14] }],
      },
    ],
  },
};
const github: SourceDraft = {
  kind: 'manual',
  entity: producer,
  source: {
    type: 'github',
    app_ref: 'fixture-app',
    installation_ids: [7],
    repository_ids: [13],
    deny_repository_ids: [14],
    events: ['pull_request'],
    actions: ['opened'],
  },
};
const input = (source: SourceDraft = github) => ({
  draft: {
    name: '  Example  ',
    provider: 'cma_codex',
    target: {
      type: 'profile' as const,
      profile: EventWorkerProfileSchema(fixtureProfile('fixture')),
    },
    sources: [source],
    partition: { version: 1, key: 'fixed' as const },
    reply: { auto_final: false, ack_after_ms: 0, sinks: [] },
    routing: {},
    credentials: { agent_key: 'fixture-agent-credential', channel_key: 'fixture-relay-credential' },
    definitions: {},
  },
  capabilities,
  entities: { '': channel },
  context: { owner: 'fixture', authEpoch: 1, draftRevision: 2, capabilityRevision: 3 },
});
const create = { kind: 'create' } as const;

it('lists complete capability states and creates real GitHub and relay draft variants', () => {
  const catalogue = (current: StudioCapabilities, sources: readonly SourceDraft[] = []) =>
    sourceCatalogue(current, sources, 'cma_codex').choices.find(
      ({ choice }) => choice.type === 'github',
    );
  expect(catalogue(capabilities)?.state).toBe('supported');
  expect(catalogue({ gateway })?.state).toBe('unavailable');
  expect(catalogue({ gateway, github: { status: 'loading' } })?.state).toBe('loading');
  expect(catalogue({ gateway, github: { status: 'unsupported' } })?.state).toBe('unsupported');
  expect(catalogue(capabilities, [github])?.state).toBe('unsupported');
  expect(
    sourceCatalogue({ gateway }, [github], 'cma_codex', producer).choices.find(
      ({ choice }) => choice.type === 'github',
    )?.state,
  ).toBe('retained-only');
  expect(createSourceDraft({ type: 'github' }, producer)).toMatchObject({
    kind: 'manual',
    source: { type: 'github', app_ref: '', installation_ids: [], repository_ids: [] },
  });
  expect(createSourceDraft({ type: 'nyxid_relay', platform: 'feishu' }, producer)).toMatchObject({
    kind: 'manual',
    source: { type: 'nyxid_relay', platform: 'feishu' },
  });
  expect(githubWebhook(capabilities, 'fixture-app')).toEqual({
    url: 'https://example.test/incoming',
    signatureHeader: 'X-Hub-Signature-256',
  });
  expect(githubWebhook({ gateway }, 'fixture-app')).toBeUndefined();
});

it('validates and reviews without allocating request identities or exposing credentials', () => {
  const uuid = vi.spyOn(crypto, 'randomUUID');
  try {
    const request = input();
    const validated = validateChannel(request, create);
    expect(validated).toMatchObject({
      valid: true,
      context: request.context,
      review: {
        name: 'Example',
        nameBytes: 7,
        sources: [{ type: 'github' }],
        reply: { automatic: false },
      },
    });
    expect(JSON.stringify(validated)).not.toContain('fixture-agent-credential');
    expect(uuid).not.toHaveBeenCalled();
    const prepared = prepareStudioSave(request, create);
    expect(prepared.valid).toBe(true);
    if (prepared.valid) {
      const body = JSON.parse(prepared.request.body);
      expect(body.sources).toEqual([github.kind === 'manual' && github.source]);
      expect(body.credentials).toEqual({ agent_key: 'fixture-agent-credential' });
      expect(prepared.request.context).toMatchObject(request.context);
      expect(prepared.request.entities['/sources/0']).toBe(producer);
      expect(
        submissionIssue('/sources/0/app_ref: Select an authorized app.', prepared.request),
      ).toMatchObject({
        code: 'server-refusal',
        severity: 'error',
        field: { entity: producer, field: '/app_ref' },
      });
    }
  } finally {
    uuid.mockRestore();
  }
});

it('scopes Connect and Agent checks and reuses field issues on final save', () => {
  const request = input();
  const missingAgent = { ...request, draft: { ...request.draft, credentials: {} } };
  expect(validateChannel(missingAgent, { kind: 'step', step: 'connect' }).valid).toBe(true);
  expect(validateChannel(missingAgent, { kind: 'step', step: 'agent' })).toMatchObject({
    valid: false,
    issues: [
      {
        code: 'credentials',
        severity: 'error',
        field: { entity: channel, field: '/credentials/agent_key' },
      },
    ],
  });
  expect(prepareStudioSave(missingAgent, create).valid).toBe(false);
  const missingSource = { ...request, draft: { ...request.draft, sources: [] } };
  expect(validateChannel(missingSource, { kind: 'step', step: 'connect' })).toMatchObject({
    valid: false,
    issues: [{ code: 'source-selection', severity: 'error' }],
  });
});

it.each([Number.MAX_SAFE_INTEGER + 1, 15])(
  'refuses an unsafe or unauthorized GitHub repository %s',
  (id) => {
    if (github.kind !== 'manual' || github.source.type !== 'github')
      throw new Error('Invalid test source.');
    const request = input({ ...github, source: { ...github.source, repository_ids: [id] } });
    const validated = validateChannel(request, create);
    const prepared = prepareStudioSave(request, create);
    expect(validated).toMatchObject({
      valid: false,
      issues: [
        {
          code: 'source-selection',
          severity: 'error',
          field: { entity: producer, field: '/repository_ids/0' },
        },
      ],
    });
    expect(prepared).toMatchObject({ valid: false, issues: validated.issues });
  },
);

it('maps a managed admission alias to its typed source identity', () => {
  const request = input({
    kind: 'managed_telegram',
    entity: producer,
    connectionRef: 'fixture-connection',
    admission: { type: 'allowlist', sender_ids: ['fixture-sender'] },
  });
  const prepared = prepareStudioSave(
    {
      ...request,
      capabilities: {
        gateway: { ...gateway, managedTelegramSetup: true },
        managedConnections: ['fixture-connection'],
      },
    },
    create,
  );
  expect(prepared.valid).toBe(true);
  if (!prepared.valid) return;
  const issue = submissionIssue(
    '/sources/0/admission/sender_ids/0: Check sender.',
    prepared.request,
  );
  expect(issue.field?.entity).toBe(producer);
  expect(issueMessage(issue, prepared.request.entities)).toBe(
    '/connection_admission/sender_ids/0: Check sender.',
  );
});
