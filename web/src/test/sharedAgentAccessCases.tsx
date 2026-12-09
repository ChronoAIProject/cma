import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { ApiError, createClient } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import { Console } from '../Console';
import type { AgentEvent, ResourcePage } from '../api/types';
import { agentClient, AGENT_TRANSCRIPT } from './agent';
import { hydrateSharedAgent, loadSharedAgent } from '../resources/loadSharedAgent';
import { detail, fixture, personalDetail, sharedHistoryEvents } from './sharedAgentFixture';

export function registerSharedAgentAccessCases() {
  it('discards rich history after policy change and rejects expired or aborted hydration', async () => {
    const test = fixture();
    const signal = new AbortController().signal;
    const snapshot = await loadSharedAgent(test.web, test.sdk, 'agt_1', signal);
    test.web.readAgentEvents = vi.fn(async () => {
      test.state.policy += 1;
      return { items: sharedHistoryEvents };
    });
    await expect(hydrateSharedAgent(test.web, test.sdk, snapshot.value, signal)).rejects.toThrow(
      'Agent access changed',
    );
    const events = vi.spyOn(test.web, 'readAgentEvents');
    events.mockClear();
    await expect(
      hydrateSharedAgent(
        test.web,
        test.sdk,
        { ...snapshot.value, deadline: Date.now() - 1 },
        signal,
      ),
    ).rejects.toThrow('Agent access changed');
    const aborted = new AbortController();
    aborted.abort();
    await expect(
      hydrateSharedAgent(test.web, test.sdk, snapshot.value, aborted.signal),
    ).rejects.toThrow();
    expect(events).not.toHaveBeenCalled();
  });

  it('clears the visible transcript when access is revoked during rich history hydration', async () => {
    let finish!: (page: ResourcePage<AgentEvent, number>) => void;
    let pending: AbortSignal | undefined;
    const replayAgent = vi.fn(() => new Promise<void>(() => {}));
    const test = fixture(['view_details', 'view_history'], {
      readAgentEvents: (_id, options) => {
        pending = options?.signal;
        return new Promise((resolve) => {
          finish = resolve;
        });
      },
      replayAgent,
    });
    test.show();
    await screen.findByText('The repository is ready.');
    await waitFor(() => expect(pending).toBeDefined());
    test.state.revoked = true;
    await act(async () => finish({ items: sharedHistoryEvents }));
    await screen.findByRole('heading', { name: 'Agent unavailable' });
    expect(screen.queryByText('The repository is ready.')).not.toBeInTheDocument();
    expect(pending?.aborted).toBe(true);
    expect(replayAgent).toHaveBeenCalledOnce();
  });

  it('clears the shared header after an initial history refusal while rechecking access', async () => {
    const test = fixture();
    let refuse: ((error: Error) => void) | undefined;
    let finish: ((response: Response) => void) | undefined;
    test.web.readAgentTranscript = () =>
      new Promise((_resolve, reject) => {
        refuse = reject;
      });
    test.show();
    await screen.findByRole('heading', { name: detail.title });
    await waitFor(() => expect(refuse).toBeDefined());
    test.fetch.mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          finish = resolve;
        }),
    );
    await act(async () => refuse?.(new ApiError(404, 'Access removed', 'resource_not_found')));
    await waitFor(() => expect(finish).toBeDefined());
    expect(screen.queryByText(detail.title)).not.toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    await act(async () =>
      finish?.(
        Response.json({ code: 'resource_not_found', detail: 'Access removed' }, { status: 404 }),
      ),
    );
    expect(await screen.findByRole('heading', { name: 'Agent unavailable' })).toBeInTheDocument();
    expect(test.readAgent).not.toHaveBeenCalled();
  });

  it('rejects nonadvancing history and mismatched Agent identities', async () => {
    const test = fixture();
    test.web.readAgentEvents = async () => ({ items: [], next: 0 });
    const snapshot = await loadSharedAgent(
      test.web,
      test.sdk,
      'agt_1',
      new AbortController().signal,
    );
    await expect(
      hydrateSharedAgent(test.web, test.sdk, snapshot.value, new AbortController().signal),
    ).rejects.toThrow('pagination did not advance');
    test.web.readAgentTranscript = async () => ({ ...AGENT_TRANSCRIPT, agentId: 'agt_foreign' });
    await expect(
      loadSharedAgent(test.web, test.sdk, 'agt_1', new AbortController().signal),
    ).rejects.toThrow('identity changed');
  });

  it('shows pending approval history without approval action buttons for a viewer', async () => {
    const test = fixture();
    test.web.readAgentTranscript = async () => ({ ...AGENT_TRANSCRIPT, throughSeq: 5 });
    test.web.readAgentEvents = async () => ({
      items: [
        {
          seq: 5,
          appendedAt: detail.created_at,
          kind: {
            type: 'approval_requested',
            approval_id: 'apr_shared',
            action: 'Review tool execution',
          },
        },
      ],
    });
    test.show();
    expect(
      await screen.findByText('Waiting for an authorized participant to answer this approval.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Allow' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Deny' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Abort' })).not.toBeInTheDocument();
  });

  it('preserves a personal draft during foreground access refresh and clears the page on refusal', async () => {
    let hold = false;
    let finish: ((response: Response) => void) | undefined;
    const sdk = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async (input) => {
        const path = new URL(String(input)).pathname;
        if (path === '/api/v1/organizations') return Response.json({ items: [] });
        if (path.endsWith('/channel-usage'))
          return Response.json({
            agent_id: 'agt_1',
            channel_usage: {
              active: false,
              has_history: false,
              first_used_at: null,
              last_used_at: null,
            },
          });
        if (hold)
          return new Promise<Response>((resolve) => {
            finish = resolve;
          });
        return Response.json(personalDetail);
      },
    });
    const web = agentClient({ resourceViews: sdk });
    render(
      <CmaClientProvider client={web}>
        <Console
          user={{
            id: 'owner',
            handle: 'Owner',
            visitor: false,
            capabilities: ['use_own_sandboxes'],
          }}
          route={{ kind: 'agent', agentId: 'agt_1' }}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
      </CmaClientProvider>,
    );
    const composer = await screen.findByRole('textbox', { name: 'Message' });
    await userEvent.setup().type(composer, 'Preserve my personal draft');
    hold = true;
    act(() => window.dispatchEvent(new Event('focus')));
    await waitFor(() => expect(finish).toBeDefined());
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    expect(composer).toHaveValue('Preserve my personal draft');
    await act(async () =>
      finish?.(
        Response.json({ code: 'resource_not_found', detail: 'Access removed' }, { status: 404 }),
      ),
    );
    expect(await screen.findByRole('heading', { name: 'Agent unavailable' })).toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    finish = undefined;
    await userEvent.setup().click(screen.getByRole('button', { name: /^Try again$/ }));
    await waitFor(() => expect(finish).toBeDefined());
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Opening Agent' })).toBeInTheDocument();
  });

  it('discards personal classification as soon as a shared response arrives and keeps it discarded during refresh', async () => {
    const sdk = createClient({
      baseUrl: 'https://fixture.invalid',
      fetch: async () => Response.json(personalDetail),
    });
    const web = agentClient({ resourceViews: sdk });
    render(
      <CmaClientProvider client={web}>
        <Console
          user={{
            id: 'owner',
            handle: 'Owner',
            visitor: false,
            capabilities: ['use_own_sandboxes'],
          }}
          route={{ kind: 'agent', agentId: 'agt_1' }}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
      </CmaClientProvider>,
    );
    await screen.findByRole('textbox', { name: 'Message' });
    const current = fixture();
    vi.spyOn(sdk.agents, 'readAccessible').mockImplementation((...args) =>
      current.sdk.agents.readAccessible(...args),
    );
    let finish:
      ((value: Awaited<ReturnType<typeof sdk.resourceAccess.effective>>) => void) | undefined;
    const effective = vi.spyOn(sdk.resourceAccess, 'effective').mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    act(() => window.dispatchEvent(new Event('focus')));
    await waitFor(() => expect(finish).toBeDefined());
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    effective.mockImplementation((...args) => current.sdk.resourceAccess.effective(...args));
    await act(async () =>
      finish?.({
        capabilities: ['view_details', 'view_history'],
        revalidate_at: null,
        policy_revision: 1,
      }),
    );
    await screen.findByText(/Your current access does not allow interaction/);
    vi.spyOn(sdk.agents, 'readAccessible').mockImplementation(() => new Promise(() => {}));
    await userEvent.setup().click(screen.getByRole('button', { name: 'More Agent actions' }));
    await userEvent.setup().click(screen.getByRole('button', { name: 'Show Agent details' }));
    await userEvent.setup().click(await screen.findByRole('button', { name: 'Refresh access' }));
    expect(screen.queryByRole('textbox', { name: 'Message' })).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Opening Agent' })).toBeInTheDocument();
  });

  it('uses the personal details drawer without private reads and clears details after revocation', async () => {
    const test = fixture();
    test.show();
    const user = userEvent.setup();
    const toggle = await screen.findByRole('button', { name: 'Show Agent details' });
    expect(screen.queryByRole('complementary', { name: 'Agent details' })).not.toBeInTheDocument();
    expect(test.fetch.mock.calls.some(([url]) => String(url).endsWith('/channel-usage'))).toBe(
      false,
    );
    await user.click(toggle);
    const panel = await screen.findByRole('complementary', { name: 'Agent details' });
    expect(await within(panel).findByText(detail.title)).toBeInTheDocument();
    expect(await within(panel).findByText('No channel activity recorded')).toBeInTheDocument();
    expect(within(panel).queryByRole('button', { name: 'Artifacts' })).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Close Agent details' }));
    expect(toggle).toHaveFocus();
    await user.click(toggle);
    expect(
      await within(screen.getByRole('complementary', { name: 'Agent details' })).findByText(
        detail.title,
      ),
    ).toBeInTheDocument();
    test.state.revoked = true;
    act(() => window.dispatchEvent(new Event('focus')));
    expect(await screen.findByRole('heading', { name: 'Agent unavailable' })).toBeInTheDocument();
    expect(screen.queryByText(detail.title)).not.toBeInTheDocument();
    for (const read of [
      test.readAgent,
      test.readWorkspace,
      test.readSandbox,
      test.readAgentResources,
    ])
      expect(read).not.toHaveBeenCalled();
  });

  it.each([
    ['2026-08-31T23:59:00Z', 'Ready'],
    ['2026-09-01T00:01:00Z', 'Paused'],
  ])('uses timestamped shared status instead of stale replay (%s)', async (appendedAt, label) => {
    const test = fixture();
    test.web.readAgentTranscript = async () => ({ ...AGENT_TRANSCRIPT, throughSeq: 5 });
    test.web.readAgentEvents = async () => ({
      items: [
        {
          seq: 5,
          appendedAt,
          kind: { type: 'status_changed', to: 'paused' },
        },
      ],
    });
    test.show();
    await screen.findByText(/Your current access does not allow interaction/);
    expect(
      await within(screen.getByRole('banner')).findByText(label, { exact: true }),
    ).toBeVisible();
  });
}
