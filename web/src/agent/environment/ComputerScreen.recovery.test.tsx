import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentEnvironment } from '@cma/client';
import { CmaClientProvider } from '../../api/context';
import { agentClient, AGENT_DETAIL } from '../../test/agent';
import { taskExperience } from '../../test/taskExperience';
import { ComputerScreen } from './ComputerScreen';
import { useAgentEnvironment } from './availability';

vi.mock('./BrowserPanel', () => ({
  BrowserPanel: ({
    controlClient,
    controlAdmission,
  }: {
    controlClient?: object;
    controlAdmission: boolean;
  }) => (
    <div aria-label="Browser view">
      {controlClient && controlAdmission && <button type="button">Take control</button>}
    </div>
  ),
  EnableBrowser: () => <button type="button">Enable browser</button>,
}));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const available = {
  state: 'available',
  reason: 'observed',
  scope: 'agent_browser',
  writable: true,
} as const;
const pending = {
  ...available,
  state: 'temporarily_unavailable',
  reason: 'observation_pending',
  writable: false,
} as const;

function observation({
  agentId = 'agent-a',
  runtime = 'boot-a',
  cold = true,
  control = true,
}: {
  agentId?: string;
  runtime?: string;
  cold?: boolean;
  control?: boolean;
} = {}): AgentEnvironment {
  return {
    agent_id: agentId,
    runtime_incarnation: runtime,
    policy_revision: 1,
    revalidate_at: cold ? new Date(Date.now() + 2000).toISOString() : null,
    access_revalidate_at: null,
    browser: cold ? pending : available,
    control: cold || !control ? pending : available,
    files: available,
    replay: available,
    operation_output: available,
    recovery: {
      schema_revision: 1,
      agent_id: agentId,
      subject_scope: 'owner',
      binding: `${agentId}:${runtime}`,
      permission_revision: 1,
      task_policy_revision: 'policy',
      runtime_incarnation: runtime,
      observed_at: new Date().toISOString(),
      revalidate_at: null,
      access_revalidate_at: null,
      screen: 'agent_browser',
      control: control ? 'available' : 'unavailable',
      enable: 'unavailable',
      actions: (
        ['open_screen', 'manual_review', ...(control ? ['take_control' as const] : [])] as const
      ).map((kind) => ({
        kind,
        entry: [],
        required_authority: '',
        effects: '',
        completion_check: '',
      })),
    },
  };
}

function fixture() {
  vi.useFakeTimers();
  const environment = vi.fn<(id: string) => Promise<AgentEnvironment>>();
  const client = agentClient({
    taskExperience: taskExperience('owner-a'),
    files: {
      environment,
      list: vi.fn(),
      read: vi.fn(),
      download: vi.fn(),
      write: vi.fn(),
      remove: vi.fn(),
    },
    browser: { read: vi.fn(), configure: vi.fn(), release: vi.fn() },
    browserControl: { read: vi.fn(), change: vi.fn() },
  });
  const prepare = vi.fn(() => true);
  const draw = ({
    agent = 'agent-a',
    owner = 'owner-a',
    runtimeVersion = 'image-a',
    authEpoch = 1,
    maySend = true,
  } = {}) => (
    <CmaClientProvider client={client}>
      <Screen
        agent={agent}
        owner={owner}
        runtimeVersion={runtimeVersion}
        authEpoch={authEpoch}
        maySend={maySend}
      />
    </CmaClientProvider>
  );
  function Screen({
    agent,
    owner,
    runtimeVersion,
    authEpoch,
    maySend,
  }: {
    agent: string;
    owner: string;
    runtimeVersion: string;
    authEpoch: number;
    maySend: boolean;
  }) {
    const observed = useAgentEnvironment(
      client.files,
      agent,
      true,
      owner,
      runtimeVersion,
      maySend,
      authEpoch,
    );
    return (
      <ComputerScreen
        agentId={agent}
        subject={owner}
        authEpoch={authEpoch}
        detail={{ ...AGENT_DETAIL, desktop: false }}
        active
        shared={false}
        environment={observed}
        lifecycleHeld={false}
        connectionRevision={0}
        running={false}
        controlsReady
        mayViewHistory
        onClose={() => {}}
        onReturnToConversation={() => {}}
        onPrepareComputerReview={maySend ? prepare : undefined}
      />
    );
  }
  return { environment, prepare, draw };
}

const recovery = () => within(screen.getByRole('region', { name: 'Browser recovery' }));
const checkAgain = () => screen.getByRole('button', { name: 'Check again' });
const settle = () => act(async () => {});
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

it.each([true, false])(
  'renders a pending Screen when independent recovery reports control=%s',
  async (control) => {
    const { environment, draw } = fixture();
    environment.mockImplementation(async () => observation({ control }));
    render(draw());
    await settle();
    expect(recovery().getByText('CMA Screen availability has not been confirmed.')).toBeVisible();
    expect(screen.queryByLabelText('Browser view')).not.toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: /Take control|Enable browser/ }),
    ).not.toBeInTheDocument();
    expect(checkAgain()).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Use my own browser' })).toBeEnabled();

    await advance(2000);
    expect(environment).toHaveBeenCalledTimes(2);
    await advance(4000);
    expect(environment).toHaveBeenCalledTimes(2);
    expect(checkAgain()).toBeEnabled();
  },
);

it('uses the short refresh on both cold reads and withholds control while the cache warms', async () => {
  const { environment, draw } = fixture();
  let completeWarmRead!: (value: AgentEnvironment) => void;
  const warmRead = new Promise<AgentEnvironment>((resolve) => {
    completeWarmRead = resolve;
  });
  environment
    .mockImplementationOnce(async () => observation())
    .mockReturnValueOnce(warmRead)
    .mockImplementationOnce(async () => observation())
    .mockImplementation(async () => observation({ cold: false }));
  render(draw());
  await settle();
  await advance(2000);
  expect(environment).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole('button', { name: 'Take control' })).not.toBeInTheDocument();
  await advance(1000);
  await act(async () => completeWarmRead(observation({ cold: false })));
  expect(screen.getByLabelText('Browser view')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Take control' })).toBeEnabled();

  // The 30 s query interval starts again after the short refresh completes.
  await advance(29999);
  expect(environment).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(environment).toHaveBeenCalledTimes(3);
  expect(screen.getByLabelText('Browser view')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Take control' })).not.toBeInTheDocument();
  expect(recovery().getByText('Browser control is currently unavailable.')).toBeVisible();
  expect(checkAgain()).toBeEnabled();
  await advance(2000);
  expect(environment).toHaveBeenCalledTimes(4);
  expect(screen.getByRole('button', { name: 'Take control' })).toBeEnabled();
});

it.each([
  { agent: 'agent-b' },
  { owner: 'owner-b' },
  { runtimeVersion: 'image-b' },
  { authEpoch: 2 },
  { maySend: false },
])('discards late manual-review authority on scope change %o', async (scope) => {
  const { environment, prepare, draw } = fixture();
  let finishConfirmation!: (value: AgentEnvironment) => void;
  const late = new Promise<AgentEnvironment>((resolve) => {
    finishConfirmation = resolve;
  });
  environment
    .mockResolvedValueOnce(observation())
    .mockReturnValueOnce(late)
    .mockImplementation(async (id) => ({
      ...observation({ agentId: id, runtime: 'boot-b' }),
      recovery: undefined,
    }));
  const view = render(draw());
  await settle();
  fireEvent.click(screen.getByRole('button', { name: 'Use my own browser' }));
  fireEvent.click(screen.getByRole('button', { name: 'Agree and prepare results' }));
  await settle();
  expect(environment).toHaveBeenCalledTimes(2);
  view.rerender(draw(scope));
  await act(async () => finishConfirmation(observation()));
  expect(prepare).not.toHaveBeenCalled();
  expect(
    screen.queryByRole('button', { name: /Use my own browser|Take control/ }),
  ).not.toBeInTheDocument();
});

it.each([{ runtime_incarnation: 'old-boot' }, { permission_revision: 2 }])(
  'keeps the fallback for a recovery plan with a mismatched scope %o',
  async (mismatch) => {
    const { environment, draw } = fixture();
    const value = observation();
    environment.mockResolvedValue({ ...value, recovery: { ...value.recovery!, ...mismatch } });
    render(draw());
    await settle();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeEnabled();
    expect(screen.queryByRole('region', { name: 'Browser recovery' })).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Browser view')).not.toBeInTheDocument();
  },
);
