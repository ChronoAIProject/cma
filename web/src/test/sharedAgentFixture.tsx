import { render } from '@testing-library/react';
import { vi, expect } from 'vitest';
import { createClient } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import type { AgentEvent } from '../api/types';
import { createAgentTransport } from '../agent/transport/client';
import { Console } from '../Console';
import { tabStorage } from '../state/persisted';
import { agentClient, AGENT_DETAIL, AGENT_TRANSCRIPT } from './agent';
import { WIRE_AGENT } from './rest';

export const detail = {
  access: 'shared',
  id: 'agt_1',
  title: 'Shared investigation',
  status: 'ready',
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-01T00:00:00Z',
};

export const personalDetail = {
  ...WIRE_AGENT,
  id: AGENT_DETAIL.id,
  workspace: { ...WIRE_AGENT.workspace, id: AGENT_DETAIL.workspace.id },
  sandbox: { ...WIRE_AGENT.sandbox, id: AGENT_DETAIL.sandbox.id },
};

export function fixture(
  initial = ['view_details', 'view_history'],
  overrides: Parameters<typeof agentClient>[0] = {},
) {
  const state = { capabilities: initial, revoked: false, policy: 1 };
  const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input));
    if (state.revoked)
      return Response.json(
        { code: 'resource_not_found', detail: 'Access removed' },
        { status: 404 },
      );
    if (url.pathname.includes('/resource-access/'))
      return Response.json({
        capabilities: state.capabilities,
        revalidate_at: new Date(Date.now() + 50_000).toISOString(),
        policy_revision: state.policy,
        shared_by: { subject: 'owner-alex', display_name: 'Alex Chen', avatar_url: null },
      });
    if (url.pathname.endsWith('/channel-usage'))
      return Response.json({
        agent_id: 'agt_1',
        channel_usage: {
          active: false,
          has_history: false,
          first_used_at: null,
          last_used_at: null,
        },
      });
    if (url.pathname.endsWith('/provenance'))
      return Response.json({
        agent_id: 'agt_1',
        created_at: detail.created_at,
        creation_origin: 'manual',
      });
    if (url.pathname.endsWith('/input')) {
      expect(init?.method).toBe('POST');
      expect(new Headers(init?.headers).get('idempotency-key')).toBeTruthy();
      return Response.json({ queued: false }, { status: 202 });
    }
    return Response.json(detail);
  });
  const sdk = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  const readAgent = vi.fn();
  const readWorkspace = vi.fn();
  const readSandbox = vi.fn();
  const readAgentResources = vi.fn();
  const web = agentClient({
    resourceViews: sdk,
    // No answer about the protocol means the older one.
    agentTransport: createAgentTransport(sdk, {
      storage: tabStorage(),
      currentUser: async () => 'reader',
    }),
    listSandboxes: async () => ({ items: [] }),
    readAgent,
    readWorkspace,
    readSandbox,
    readAgentResources,
    readAgentProvenance: (id, options) => sdk.agents.provenance(id, options),
    ...overrides,
  });
  const show = () =>
    render(
      <CmaClientProvider client={web}>
        <Console
          user={{
            id: 'reader',
            handle: 'Reader',
            visitor: false,
            capabilities: ['use_own_sandboxes'],
          }}
          route={{ kind: 'agent', agentId: 'agt_1' }}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
      </CmaClientProvider>,
    );
  return {
    state,
    sdk,
    web,
    show,
    fetch,
    readAgent,
    readWorkspace,
    readSandbox,
    readAgentResources,
  };
}

export const sharedHistoryEvents: AgentEvent[] = [
  { type: 'turn_started', turn_sequence: 1 },
  { type: 'owner_message', content: 'Inspect this repository.' },
  { type: 'tool_call_started', call_id: 'read', title: 'Read files' },
  { type: 'approval_requested', approval_id: 'approval', action: 'Write files' },
  { type: 'approval_resolved', approval_id: 'approval', decision: 'allow' },
  { type: 'tool_call_updated', call_id: 'read', status: 'completed' },
  { type: 'agent_message', content: 'The repository is ready.' },
  { type: 'turn_completed', turn_sequence: 1 },
].map((kind, index) => ({ seq: index + 1, appendedAt: detail.created_at, kind }));

export const sharedHistoryTranscript = {
  ...AGENT_TRANSCRIPT,
  throughSeq: 8,
  turns: AGENT_TRANSCRIPT.turns.map((turn) => ({
    ...turn,
    messages: turn.messages.map((message) => ({
      ...message,
      sequence: message.role === 'assistant' ? 7 : 2,
    })),
  })),
};
