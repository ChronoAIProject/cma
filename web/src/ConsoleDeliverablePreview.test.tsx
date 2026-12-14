import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient, type AnswerDeliverable } from '@cma/client';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from './test/agent';
import { renderAgentRoute } from './test/renderAgentRoute';
import { WIRE_AGENT } from './test/rest';
import './test/connectedAccounts';

const first: AnswerDeliverable = {
  id: `delivery_${'a'.repeat(64)}`,
  reference: {
    agent_id: 'agt_1',
    resource: { kind: 'live_file', path: 'first.txt' },
    name: 'first.txt',
    media_type: 'application/octet-stream',
    size_bytes: 3,
    sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  },
  status: 'unchecked',
};
const second: AnswerDeliverable = {
  ...first,
  id: `delivery_${'b'.repeat(64)}`,
  reference: {
    ...first.reference,
    name: 'second.md',
    resource: { kind: 'document', id: `doc_${'b'.repeat(32)}`, revision: 1 },
    media_type: 'text/markdown',
  },
};
const marker = (item: AnswerDeliverable) =>
  `<!--cma-deliverable:v1:${btoa(JSON.stringify(item.reference)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')}-->`;

afterEach(() => vi.restoreAllMocks());

it.each([1440, 390, 320])(
  'previews two answer resources at %ipx with draft and history preserved across the mobile panel switch',
  async (width) => {
    let denied = false;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(
      new DOMRect(0, 0, width, 844),
    );
    const sdk = createClient({
      baseUrl: 'https://cma.test',
      fetch: async (input) => {
        const path = new URL(String(input)).pathname;
        if (!path.includes('/answers/'))
          return Response.json({
            ...WIRE_AGENT,
            id: 'agt_1',
            workspace: { ...WIRE_AGENT.workspace, id: AGENT_DETAIL.workspace.id },
            sandbox: { ...WIRE_AGENT.sandbox, id: AGENT_DETAIL.sandbox.id },
          });
        const identity = { agent_id: 'agt_1', answer_id: 'event:3', turn_sequence: 1 };
        if (path.endsWith('/download'))
          return new Response('abc', { headers: { 'content-type': 'application/octet-stream' } });
        return Response.json(
          path.endsWith('/deliverables')
            ? { ...identity, items: [first, second] }
            : {
                ...identity,
                item: denied
                  ? { ...first, status: 'denied' }
                  : path.endsWith(first.id)
                    ? first
                    : second,
              },
        );
      },
    });
    vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
      capabilities: ['view_details'],
      owner: { kind: 'person', is_current_person: true },
      policy_revision: 1,
      revalidate_at: new Date(Date.now() + 50_000).toISOString(),
    });
    const turn = AGENT_TRANSCRIPT.turns[0]!;
    const client = agentClient({
      resourceViews: sdk,
      deliverables: sdk.agents,
      readAgentTranscript: async () => ({
        ...AGENT_TRANSCRIPT,
        turns: [
          {
            ...turn,
            messages: turn.messages!.map((message) =>
              message.role === 'assistant'
                ? {
                    ...message,
                    content: `The repository is ready.\n${marker(first)}\n${marker(second)}`,
                  }
                : message,
            ),
          },
        ],
      }),
    });
    await renderAgentRoute(() =>
      render(
        <CmaClientProvider client={client}>
          <Console
            user={{
              id: 'owner',
              handle: 'owner',
              visitor: false,
              capabilities: ['use_own_sandboxes'],
            }}
            route={{ kind: 'agent', agentId: 'agt_1' }}
            onNavigate={vi.fn()}
            onSignOut={vi.fn()}
          />
        </CmaClientProvider>,
      ),
    );
    const composer = await screen.findByRole('textbox', { name: 'Message' });
    fireEvent.change(composer, { target: { value: 'My unsent draft' } });
    const history = document.querySelector('.agent-surface__conversation')!;
    Object.defineProperties(history, {
      scrollHeight: { value: 1000 },
      clientHeight: { value: 200 },
    });
    history.scrollTop = 1000;
    fireEvent.scroll(history);
    history.scrollTop = 85;
    fireEvent.scroll(history);
    const firstCard = await screen.findByRole('button', { name: 'Preview first.txt' });
    fireEvent.click(firstCard);
    let preview = await screen.findByRole('complementary', { name: 'Deliverable preview' });
    expect(
      await within(preview).findByRole('textbox', { name: 'Contents of first.txt' }),
    ).toHaveValue('abc');
    expect(document.querySelector('.frame__center')?.hasAttribute('inert')).toBe(width < 720);
    expect(composer).toBeEnabled();
    expect(firstCard).toHaveAttribute('aria-pressed', 'true');
    if (width < 720)
      fireEvent.click(within(preview).getByRole('button', { name: 'Close preview' }));
    const secondCard = screen.getByRole('button', { name: 'Preview second.md' });
    fireEvent.click(secondCard);
    preview = screen.getByRole('complementary', { name: 'Deliverable preview' });
    expect(await within(preview).findByText('abc')).toBeVisible();
    expect(firstCard).toHaveAttribute('aria-pressed', 'false');
    history.scrollTop = 130;
    fireEvent.click(within(preview).getByRole('button', { name: 'Close preview' }));
    expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    expect(composer).toHaveValue('My unsent draft');
    expect(document.querySelector('.agent-surface__conversation')).toBe(history);
    expect(history.scrollTop).toBe(85);
    expect(secondCard).toHaveFocus();
    denied = true;
    fireEvent.click(firstCard);
    await waitFor(() => {
      expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
      expect(firstCard).toHaveFocus();
    });
    expect(composer).toHaveValue('My unsent draft');
  },
);
