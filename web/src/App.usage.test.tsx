import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { CmaClientProvider } from './api/context';
import { AuthContextProvider } from './auth/context';
import { createMockAuthProvider } from './test/mock';
import { agentClient } from './test/agent';
import { renderAgentRoute } from './test/renderAgentRoute';
import { metricsClient, reportFixture } from './usage/metrics/testFixtures';
import { mockConnectedAccount } from './test/connectedAccounts';
// These assertions exercise navigation and retention, with the real Usage view loaded.
import './usage/UsageDialog';

vi.mock('./usage/metrics/MetricChart', () => ({ MetricChart: () => <p>Measured chart</p> }));
afterEach(() => window.history.replaceState(null, '', '/'));
it.each([false, true])(
  'keeps the Agent editor and resumes the stream with measured visibility=%s across Usage',
  async (measured) => {
    mockConnectedAccount('mock-subject');
    window.history.replaceState(null, '', '/agents/agt_1');
    const actor = userEvent.setup();
    const metrics = metricsClient(false);
    metrics.create.mockResolvedValue({
      ...reportFixture(false),
      scope: { principal: 'mock-subject', admin: false },
    });
    const replay = vi
      .fn<NonNullable<ReturnType<typeof agentClient>['replayAgent']>>()
      .mockImplementation(
        async (_id, options) =>
          new Promise<void>((resolve) =>
            options.signal?.addEventListener('abort', () => resolve()),
          ),
      );
    const run = vi.fn();
    const adminMetrics = metricsClient(true);
    const client = agentClient({
      replayAgent: replay,
      runAgent: run,
      usageViews: {
        readMeasuredUsage: vi.fn().mockResolvedValue(measured),
        usageMetrics: metrics,
        usage: { events: vi.fn().mockResolvedValue({ items: [], next: null }) },
        agents: { list: vi.fn(), read: vi.fn() },
      },
    });
    await renderAgentRoute(() =>
      render(
        <AuthContextProvider
          provider={createMockAuthProvider({
            initiallyAuthenticated: true,
            capabilities: ['use_own_sandboxes', 'read_all_sandboxes'],
          })}
        >
          <CmaClientProvider client={{ ...client, ...{ adminUsageMetrics: adminMetrics } }}>
            <App />
          </CmaClientProvider>
        </AuthContextProvider>,
      ),
    );
    const editor = await screen.findByRole('textbox', { name: 'Message' });
    const context = await screen.findByRole('button', { name: 'Context usage' });
    const tokens = screen.getByRole('button', { name: 'Turn token usage' });
    await waitFor(() => expect(tokens).toHaveAccessibleDescription(/120 input/));
    expect(context).toHaveAccessibleDescription(/400 \/ 1,000/);
    expect(screen.getByText('Settings unavailable')).toBeVisible();
    expect(screen.queryByRole('button', { name: /^Model and reasoning effort:/ })).toBeNull();
    expect(context).not.toHaveAttribute('title');
    act(() => context.focus());
    expect(await screen.findByRole('tooltip')).toHaveTextContent('400 / 1,000');
    await actor.keyboard('{Escape}');
    expect(context).toHaveFocus();
    fireEvent.change(editor, { target: { value: 'Preserve this unsent draft' } });
    const trigger = screen.getByRole('button', { name: /Account menu for/ });
    await actor.click(trigger);
    await act(async () => {
      await actor.click(screen.getByRole('menuitem', { name: 'Usage' }));
    });
    const dialog = await screen.findByRole('dialog', { name: 'Your usage' });
    expect(replay).toHaveBeenCalledTimes(1);
    expect(replay.mock.calls[0]![1].signal?.aborted).toBe(true);
    expect(window.location.pathname).toBe('/usage');
    const saved = window.history.state;
    await within(dialog).findByRole('button', { name: 'Research Sandbox' });
    expect(within(dialog).getByRole('heading', { name: 'Allocation overview' })).toBeVisible();
    await actor.click(within(dialog).getByRole('tab', { name: 'Resource usage' }));
    const allocation = within(dialog).getByRole('region', { name: 'Allocated resource-hours' });
    expect(allocation).toHaveTextContent('CPU (core-hours)');
    expect(allocation).toHaveTextContent('Disk (GiB-hours)');
    expect(
      within(dialog).getByRole('region', { name: 'Allocation comparison chart' }),
    ).toHaveTextContent('1 of 25,001 Sandboxes on this page.');
    expect(dialog).not.toHaveTextContent('Total tokens:');
    expect(context).toBeInTheDocument();
    expect(tokens).toBeInTheDocument();
    expect(metrics.create).toHaveBeenCalledTimes(1);
    expect(adminMetrics.create).not.toHaveBeenCalled();
    if (measured)
      await actor.click(await within(dialog).findByRole('button', { name: 'Memory working set' }));
    else {
      expect(
        within(dialog).queryByRole('button', { name: 'Memory working set' }),
      ).not.toBeInTheDocument();
      expect(
        within(dialog).getByRole('region', { name: 'Allocated capacity now' }),
      ).toBeInTheDocument();
      expect(metrics.series).not.toHaveBeenCalled();
    }
    expect(metrics.create).toHaveBeenCalledTimes(1);
    expect(editor).toBeInTheDocument();
    await actor.click(within(dialog).getByRole('tab', { name: 'Sandboxes' }));
    const sandboxRow = within(dialog).getByRole('button', { name: 'Research Sandbox' });
    await actor.click(sandboxRow);
    await within(dialog).findByRole('region', { name: 'Sandbox usage details' });
    await actor.keyboard('{Escape}');
    expect(
      within(dialog).queryByRole('region', { name: 'Sandbox usage details' }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: 'Your usage' })).toBeVisible();
    expect(window.location.pathname).toBe('/usage');
    expect(sandboxRow).toHaveFocus();
    await actor.keyboard('{Escape}');
    await waitFor(() => expect(window.location.pathname).toBe('/agents/agt_1'));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(editor);
    expect(screen.getByRole('button', { name: 'Context usage' })).toBe(context);
    expect(screen.getByRole('button', { name: 'Turn token usage' })).toBe(tokens);
    expect(tokens).toHaveAccessibleDescription(/120 input/);
    expect(editor).toHaveValue('Preserve this unsent draft');
    expect(trigger).toHaveFocus();
    await waitFor(() => expect(replay).toHaveBeenCalledTimes(2));
    expect(replay.mock.calls[1]![1].signal?.aborted).toBe(false);
    expect(run).not.toHaveBeenCalled();
    act(() => {
      window.history.replaceState(saved, '', '/usage');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });
    await screen.findByRole('dialog', { name: 'Your usage' });
    expect(editor).toHaveValue('Preserve this unsent draft');
    expect(replay).toHaveBeenCalledTimes(2);
    expect(replay.mock.calls[1]![1].signal?.aborted).toBe(true);
  },
);
