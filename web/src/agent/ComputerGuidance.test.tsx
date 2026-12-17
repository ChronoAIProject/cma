import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type {
  AgentBrowserClient,
  BrowserObservation,
  AgentEnvironment,
  EnvironmentFeature,
} from '@cma/client';
import { CmaClientProvider } from '../api/context';
import { agentClient, AGENT_DETAIL } from '../test/agent';
import { fixture as sharedAgentFixture } from '../test/sharedAgentFixture';
import { taskExperience } from '../test/taskExperience';
import { TASK_GUIDES } from '../services/taskHelpContent';
import { AgentSidePanel, type AgentPanel } from './AgentSidePanel';
import { Composer } from './Composer';
import { ComputerContext } from './environment/context';
import { AgentComputerObservation } from './environment/observation';
import { environmentFixture } from './environmentReview.fixture';

afterEach(() => vi.restoreAllMocks());
const restriction = 'Live screen is not enabled';
const desktopRequirement =
  'Live screen and browser controls require a Desktop Sandbox. Start or switch to a Desktop Sandbox.';
const filesUnavailable = 'File browsing is not available for this environment.';

function fixture(
  options: {
    state?: EnvironmentFeature['state'];
    policy?: boolean;
    shared?: boolean;
    incarnation?: string | null;
    policyRead?: 'pending' | 'failed' | 'wrong-owner';
    preparing?: boolean;
    running?: boolean;
    controlsUnavailable?: boolean;
    steeringMode?: 'queue' | 'interrupt';
  } = {},
) {
  const feature = { ...environmentFixture.browser, state: options.state ?? 'not_enabled' };
  const value: AgentEnvironment = {
    ...environmentFixture,
    runtime_incarnation: options.incarnation === undefined ? 'runtime-one' : options.incarnation,
    browser: feature,
    files: feature,
  };
  const environment = vi.fn(async () => value);
  const browser: BrowserObservation = {
    agent_id: 'agt_1',
    runtime_incarnation: 'runtime-one',
    context_id: null,
    state: 'ready' as const,
    location: 'Blank page',
    frame: null,
    observers: 0,
    captures: 0,
    bytes: 0,
    min_interval_ms: 1000,
    fresh_for_ms: 3000,
    max_frame_bytes: 262144,
    max_observers: 16,
  };
  const configure = vi.fn<AgentBrowserClient['configure']>(async () => browser);
  const read = vi.fn();
  const write = vi.fn();
  const readBrowser = vi.fn();
  const send = vi.fn();
  const client = agentClient({
    resourceViews: options.shared ? sharedAgentFixture().sdk : undefined,
    files: {
      environment,
      list: vi.fn(async () => []),
      read,
      write,
      remove: vi.fn(),
      download: vi.fn(),
    },
    browser: { configure, read: readBrowser, release: vi.fn() },
    taskExperience:
      options.policyRead === 'pending'
        ? { read: () => new Promise(() => {}) }
        : options.policyRead === 'failed'
          ? {
              read: async () => {
                throw new Error('unavailable');
              },
            }
          : taskExperience(
              options.policyRead === 'wrong-owner' ? 'another-owner' : 'owner',
              options.policy ?? false,
            ),
  });
  const observation = new AgentComputerObservation({ client, subject: 'owner', agentId: 'agt_1' });
  function View({
    canContinue = true,
    runtimeVersion = 'runtime-one',
  }: {
    canContinue?: boolean;
    runtimeVersion?: string;
  }) {
    const [panel, setPanel] = useState<AgentPanel>('browser');
    return (
      <CmaClientProvider client={client}>
        <ComputerContext value={observation}>
          <Composer
            status="ready"
            running={options.running ?? false}
            controlsUnavailable={options.controlsUnavailable}
            steeringMode={options.steeringMode}
            queueWhileRunning
            busy={false}
            inputAvailability={{ allowed: canContinue }}
            onSend={send}
            onStop={vi.fn()}
          />
          <AgentSidePanel
            agentId="agt_1"
            viewerId="owner"
            shared={options.shared ?? false}
            detail={{ ...AGENT_DETAIL, desktop: false }}
            panel={panel}
            onSelect={setPanel}
            onClose={vi.fn()}
            onAccessChanged={vi.fn()}
            observation={observation}
            resourceAvailability={
              options.preparing
                ? { state: 'inactive', notice: 'Preparing your environment.' }
                : { state: 'live', runtimeVersion }
            }
          />
        </ComputerContext>
      </CmaClientProvider>
    );
  }
  return { View, environment, configure, read, write, send, value, observation, readBrowser };
}

it('shows the Desktop requirement in Files help and returns to the composer without writes', async () => {
  const f = fixture();
  const view = render(<f.View />);
  expect(await screen.findByText(filesUnavailable)).toBeVisible();
  const tab = within(screen.getByRole('tabpanel'));
  expect(tab.queryByText(restriction)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Reconnect' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Enable browser' })).toBeNull();
  fireEvent.click(tab.getByRole('button', { name: 'About Computer tools' }));
  const help = await screen.findByRole('dialog', { name: 'About Computer tools' });
  expect(within(help).getByText(desktopRequirement)).toBeVisible();
  expect(TASK_GUIDES['environments-and-capacity'].scenarios).toContainEqual(
    expect.objectContaining({
      title: 'Understand Computer capabilities',
      state: desktopRequirement,
    }),
  );
  fireEvent.keyDown(help, { key: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  fireEvent.click(tab.getByRole('button', { name: 'Back to conversation' }));
  await waitFor(() => expect(screen.getByRole('textbox', { name: 'Message' })).toHaveFocus());
  view.rerender(<f.View canContinue={false} />);
  expect(tab.queryByRole('button', { name: 'Back to conversation' })).toBeNull();
  expect(tab.queryByText('You can continue the conversation')).toBeNull();
  expect(f.configure).not.toHaveBeenCalled();
  expect(f.read).not.toHaveBeenCalled();
  expect(f.write).not.toHaveBeenCalled();
  expect(f.send).not.toHaveBeenCalled();
});

it.each([
  { running: false, steeringMode: 'queue' as const, available: true },
  { running: true, steeringMode: 'queue' as const, available: true },
  { running: true, steeringMode: 'interrupt' as const, available: false },
])('matches input admission when response controls are unbound: %j', async (state) => {
  const f = fixture({ ...state, controlsUnavailable: true });
  render(<f.View />);
  await within(screen.getByRole('tabpanel')).findByText(filesUnavailable);
  const back = screen.queryByRole('button', { name: 'Back to conversation' });
  if (state.available) expect(back).toBeVisible();
  else expect(back).toBeNull();
  expect(f.configure).not.toHaveBeenCalled();
  expect(f.send).not.toHaveBeenCalled();
});

it.each(['pending', 'failed', 'wrong-owner'] as const)(
  'does not claim a confirmed policy restriction for a %s policy read',
  async (policyRead) => {
    const f = fixture({ policyRead });
    render(<f.View />);
    const tab = within(screen.getByRole('tabpanel'));
    expect(await tab.findByText(filesUnavailable)).toBeVisible();
    expect(tab.queryByText(restriction)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Enable browser' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Reconnect' })).toBeNull();
    expect(f.configure).not.toHaveBeenCalled();
  },
);

it('keeps Standard Files across a permitted runtime replacement', async () => {
  const f = fixture({ policy: true });
  const view = render(<f.View />);
  await within(screen.getByRole('tabpanel')).findByText(filesUnavailable);
  let finishOldRead: (value: AgentEnvironment) => void = () => {
    throw new Error('Expected old read');
  };
  f.environment.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishOldRead = resolve;
      }),
  );
  fireEvent.focus(window);
  await waitFor(() => expect(f.environment).toHaveBeenCalledTimes(2));
  f.environment.mockResolvedValue({ ...f.value, runtime_incarnation: 'runtime-two' });
  view.rerender(<f.View runtimeVersion="runtime-two" />);
  await waitFor(() => expect(f.environment).toHaveBeenCalledTimes(3));
  await act(async () => finishOldRead(f.value));
  expect(screen.getByRole('tab', { name: 'Files' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.queryByRole('tab', { name: 'Screen' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Enable browser' })).toBeNull();
  expect(f.readBrowser).not.toHaveBeenCalled();
  expect(f.configure).not.toHaveBeenCalled();
  expect(f.send).not.toHaveBeenCalled();
});

it.each([{ shared: true }, { incarnation: null }])(
  'does not offer Enable without owner/runtime authority: %j',
  async (options) => {
    const f = fixture({ ...options, policy: true });
    render(<f.View />);
    const tab = within(screen.getByRole('tabpanel'));
    expect(
      await tab.findByText(
        options.shared ? 'You do not have access to these files.' : filesUnavailable,
      ),
    ).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Enable browser' })).toBeNull();
    expect(tab.queryByText(restriction)).toBeNull();
    expect(f.configure).not.toHaveBeenCalled();
  },
);

it.each(['temporarily_unavailable', 'forbidden'] as const)(
  'keeps %s distinct from not-enabled and retains a useful check',
  async (state) => {
    const f = fixture({ state });
    render(<f.View />);
    const tab = within(screen.getByRole('tabpanel'));
    const retry = await tab.findByRole('button', { name: /Try again|Check again/ });
    if (state === 'temporarily_unavailable') {
      const notice = tab.getByText('We couldn’t check file availability.');
      expect(notice).toBeVisible();
      expect(screen.queryByRole('button', { name: 'Reconnect' })).toBeNull();
    }
    fireEvent.click(retry);
    await waitFor(() => expect(f.environment).toHaveBeenCalledTimes(2));
    expect(tab.queryByText(restriction)).toBeNull();
    expect(tab.queryByText('Live screen is not enabled')).toBeNull();
    expect(f.configure).not.toHaveBeenCalled();
  },
);

it('keeps preparation separate and does not advertise disabled capability actions', async () => {
  const f = fixture({ preparing: true });
  render(<f.View />);
  expect(screen.getByText('Preparing your environment.')).toBeVisible();
  expect(screen.queryByText(restriction)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Enable browser' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Reconnect' })).toBeNull();
  expect(f.environment).not.toHaveBeenCalled();
});

it('withdraws the conversation action when its composer unmounts', async () => {
  const f = fixture();
  const view = render(<f.View />);
  await screen.findByRole('button', { name: 'Back to conversation' });
  view.unmount();
  expect(f.observation.conversationSnapshot()).toBeUndefined();
  act(() => f.observation.returnToConversation());
  expect(f.send).not.toHaveBeenCalled();
});
