import '../test/connectedAccounts';
import { ApiError, createClient } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from './controller';
import { DesktopPanel } from './DesktopPanel';
import type { StopState } from './live';
import type { StopRequestResult } from './useStopCommands';
import { prepareDesktop } from './desktopPreparation';
import { desktopSocket, stubDesktopSockets } from './desktopPreparation.fixture';
import { binding, harness, interruptWith, item, json, page } from './transport/controller.fixture';
import { commandStatus, controlReceipt, queuedStatus } from './transport/controls.fixture';

type Connection = EventTarget & {
  viewOnly: boolean;
  resizeSession: boolean;
  disconnect: () => void;
  url: string | WebSocket;
  messages: unknown[];
  painted: boolean;
  focus: () => void;
  blur: () => void;
  canvas: HTMLCanvasElement;
};
const { connections } = vi.hoisted(() => ({ connections: [] as Connection[] }));
vi.mock('@novnc/novnc', () => ({
  default: class extends EventTarget {
    scaleViewport = false;
    resizeSession = false;
    viewOnly = false;
    painted = true;
    messages: unknown[] = [];
    focus = vi.fn();
    blur = vi.fn();
    sendKey = vi.fn();
    canvas = document.createElement('canvas');
    disconnect = vi.fn(() => this.canvas.remove());
    constructor(
      target: HTMLElement,
      readonly url: string | WebSocket,
    ) {
      super();
      if (typeof url !== 'string') url.onmessage = (event) => this.messages.push(event.data);
      Object.defineProperty(this.canvas, 'getContext', {
        value: () => ({
          getImageData: () => ({ data: new Uint8ClampedArray([0, 0, 0, this.painted ? 255 : 0]) }),
        }),
      });
      this.canvas.tabIndex = -1;
      target.append(this.canvas);
      connections.push(this);
    }
  },
}));
beforeEach(() => {
  connections.length = 0;
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it('attaches the prepared stream once with input disabled, then reconnects normally', async () => {
  stubDesktopSockets();
  const preparation = { context: {}, owner: 'alice' };
  prepareDesktop(preparation.context, 'agt_demo', preparation.owner)?.handoff();
  const socket = desktopSocket();
  const greeting = new Uint8Array([82, 70, 66]).buffer;
  socket.receive(greeting);
  const view = render(
    <DesktopPanel
      runtimeReady
      agentId="agt_demo"
      running={false}
      onClose={vi.fn()}
      preparation={preparation}
    />,
  );
  await waitFor(() => expect(connections).toHaveLength(1));
  const first = connectionAt(0);
  expect(first.url).toBe(socket);
  expect(first.messages).toEqual([greeting]);
  expect(first.viewOnly).toBe(true);
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  act(() => first.dispatchEvent(new Event('connect')));
  expect(first.viewOnly).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(first.viewOnly).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Reconnect' }));
  await waitFor(() => expect(connections).toHaveLength(2));
  expect(first.disconnect).toHaveBeenCalledOnce();
  expect(connectionAt(1).url).toContain('/agents/agt_demo/desktop/ws');
  expect(connectionAt(1).viewOnly).toBe(true);
  view.unmount();
});

it('waits for readiness after a prepared socket is refused', async () => {
  vi.useFakeTimers();
  stubDesktopSockets();
  const preparation = { context: {}, owner: 'alice' };
  prepareDesktop(preparation.context, 'agt_starting', preparation.owner)?.handoff();
  desktopSocket().fail();

  const sdk = createClient({ baseUrl: 'https://fixture.invalid' });
  const discover = vi
    .spyOn(sdk.agents, 'desktop')
    .mockRejectedValueOnce(
      new ApiError(503, 'Display starting', 'desktop_starting', undefined, 1_000),
    )
    .mockResolvedValue({ websocket_url: '/api/v1/agents/agt_starting/desktop/ws' });
  const view = render(
    <CmaClientProvider client={agentClient({ resourceViews: sdk })}>
      <DesktopPanel
        runtimeReady
        agentId="agt_starting"
        running={false}
        onClose={vi.fn()}
        preparation={preparation}
      />
    </CmaClientProvider>,
  );

  await act(() => vi.advanceTimersByTimeAsync(999));
  expect(discover).toHaveBeenCalledTimes(1);
  expect(connections).toHaveLength(0);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(discover).toHaveBeenCalledTimes(2);
  expect(connections).toHaveLength(1);
  expect(connectionAt(0).url).toContain('/agents/agt_starting/desktop/ws');
  act(() => connectionAt(0).dispatchEvent(new Event('connect')));
  await act(() => vi.advanceTimersByTimeAsync(50));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
});

function connectionAt(index: number): Connection {
  const connection = connections[index];
  if (!connection) throw new Error(`Missing desktop connection ${index}`);
  return connection;
}

it('waits through startup and reconnects after revival without retaining input control', async () => {
  vi.useFakeTimers();
  const draw = (runtimeReady: boolean) => (
    <DesktopPanel
      agentId="agt_starting"
      runtimeReady={runtimeReady}
      running={false}
      onClose={vi.fn()}
    />
  );
  const view = render(draw(false));
  await act(async () => vi.advanceTimersByTime(60_000));
  expect(connections).toHaveLength(0);
  expect(screen.getByRole('status')).toHaveTextContent('Waiting for your machine');
  expect(screen.getByRole('button', { name: 'Reconnect' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  await act(async () => view.rerender(draw(true)));
  const first = connectionAt(0);
  act(() => first.dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(first.viewOnly).toBe(false);
  view.rerender(draw(false));
  expect(first.viewOnly).toBe(true);
  expect(first.disconnect).toHaveBeenCalledOnce();
  await act(async () => vi.advanceTimersByTime(60_000));
  expect(connections).toHaveLength(1);
  await act(async () => view.rerender(draw(true)));
  const revived = connectionAt(1);
  act(() => revived.dispatchEvent(new Event('connect')));
  act(() => first.dispatchEvent(new Event('disconnect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(revived.viewOnly).toBe(true);
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
});

it('requires explicit control and returns input to the running Agent on request', async () => {
  const onClose = vi.fn();
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={onClose} />,
  );
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  await waitFor(() => expect(connections).toHaveLength(1));
  const connection = connectionAt(0);
  expect(connection.viewOnly).toBe(true);
  expect(connection.resizeSession).toBe(false);
  act(() => connection.dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(connection.viewOnly).toBe(false);
  expect(connection.canvas).toHaveFocus();
  view.rerender(<DesktopPanel runtimeReady agentId="agt_demo" running onClose={onClose} />);
  expect(connection.viewOnly).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(connection.viewOnly).toBe(true);
  expect(screen.getByRole('button', { name: 'Stop Agent and take control' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(connection.viewOnly).toBe(true);
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeEnabled();
  expect(screen.getByRole('status')).toHaveTextContent('Agent is working');
  view.rerender(<DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={onClose} />);
  expect(connection.viewOnly).toBe(true);
  expect(screen.getByText('The Agent is paused. The desktop is idle.')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Close machine desktop' }));
  expect(onClose).toHaveBeenCalledOnce();
  view.unmount();
  expect(connection.disconnect).toHaveBeenCalledOnce();
});

it('reconnects automatically with input disabled and releases the previous stream', async () => {
  vi.useFakeTimers();
  const view = render(
    <DesktopPanel runtimeReady agentId="agt/one" running={false} onClose={vi.fn()} />,
  );
  await act(async () => {});
  const previous = connectionAt(0);
  expect(previous.url).toContain('/agents/agt%2Fone/desktop/ws');
  act(() => previous.dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(previous.viewOnly).toBe(false);
  act(() => previous.dispatchEvent(new Event('disconnect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connection lost');
  await act(() => vi.advanceTimersByTimeAsync(999));
  expect(connections).toHaveLength(1);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(connections).toHaveLength(2);
  const current = connectionAt(1);
  expect(previous.disconnect).toHaveBeenCalledOnce();
  expect(current.viewOnly).toBe(true);
  act(() => current.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeEnabled();
  view.unmount();
  expect(current.disconnect).toHaveBeenCalledOnce();
});

it('keeps the live viewer and controls mounted when entering and leaving full screen', async () => {
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />,
  );
  await waitFor(() => expect(connections).toHaveLength(1));
  const panel = screen.getByRole('region', { name: 'Machine desktop' });
  const request = vi.fn(async () => {
    Object.defineProperty(document, 'fullscreenElement', { configurable: true, value: panel });
    document.dispatchEvent(new Event('fullscreenchange'));
  });
  const exit = vi.fn(async () => {
    Object.defineProperty(document, 'fullscreenElement', { configurable: true, value: null });
    document.dispatchEvent(new Event('fullscreenchange'));
  });
  Object.defineProperty(panel, 'requestFullscreen', { configurable: true, value: request });
  Object.defineProperty(document, 'exitFullscreen', { configurable: true, value: exit });
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Full screen' })));
  expect(request).toHaveBeenCalledOnce();
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeInTheDocument();
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Exit full screen' })));
  expect(exit).toHaveBeenCalledOnce();
  expect(connections).toHaveLength(1);
  expect(connectionAt(0).disconnect).not.toHaveBeenCalled();
  view.unmount();
});

it('keeps loading until the first painted screen, including a real black desktop', async () => {
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />,
  );
  await waitFor(() => expect(connections).toHaveLength(1));
  vi.useFakeTimers();
  const connection = connectionAt(0);
  connection.painted = false;
  act(() => connection.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('status')).toHaveTextContent('Loading the desktop screen');
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  act(() => vi.advanceTimersByTime(1_000));
  expect(view.container.querySelector('.agent-desktop__loading')).toBeInTheDocument();
  connection.painted = true;
  act(() => vi.advanceTimersByTime(50));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeEnabled();
  expect(view.container.querySelector('.agent-desktop__loading')).not.toBeInTheDocument();
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
});

it('shows each handoff for five seconds, replaces stale notices, and retains the control status', async () => {
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />,
  );
  await waitFor(() => expect(connections).toHaveLength(1));
  vi.useFakeTimers();
  act(() => connectionAt(0).dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(connectionAt(0).canvas).toHaveFocus();
  expect(screen.getByText('You have control. Click and type on the desktop.')).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(4_000));
  view.rerender(<DesktopPanel runtimeReady agentId="agt_demo" running onClose={vi.fn()} />);
  expect(
    screen.queryByText('You have control. Click and type on the desktop.'),
  ).not.toBeInTheDocument();
  expect(screen.getByText('The Agent has control. Watch its actions here.')).toBeInTheDocument();
  act(() => vi.advanceTimersByTime(4_999));
  expect(view.container.querySelector('.agent-desktop__notice')).toHaveAttribute(
    'data-presence',
    'visible',
  );
  act(() => vi.advanceTimersByTime(1));
  expect(view.container.querySelector('.agent-desktop__notice')).toHaveAttribute('inert');
  act(() => vi.advanceTimersByTime(200));
  expect(view.container.querySelector('.agent-desktop__notice')).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Agent is working');
  view.unmount();
});

it('automatically recovers after a missing first frame and cancels the old loading timers', async () => {
  vi.useFakeTimers();
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />,
  );
  await act(async () => {});
  const connection = connectionAt(0);
  connection.painted = false;
  act(() => connection.dispatchEvent(new Event('connect')));
  act(() => vi.advanceTimersByTime(30_000));
  expect(screen.getByRole('status')).toHaveTextContent('taking longer than expected');
  expect(connection.disconnect).toHaveBeenCalledOnce();
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  await act(() => vi.advanceTimersByTimeAsync(1000));
  const next = connectionAt(1);
  act(() => next.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  act(() => connection.dispatchEvent(new Event('disconnect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(next.viewOnly).toBe(true);
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
});

it('restores a lost display with input revoked and bounds automatic recovery', async () => {
  vi.useFakeTimers();
  const view = render(
    <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />,
  );
  await act(async () => {});
  const first = connectionAt(0);
  act(() => first.dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Control desktop' }));
  expect(first.viewOnly).toBe(false);
  act(() => first.canvas.dispatchEvent(new Event('contextlost')));
  expect(first.viewOnly).toBe(true);
  expect(screen.getByRole('status')).toHaveTextContent('Restoring the desktop display');
  expect(screen.getByRole('button', { name: 'Control desktop' })).toBeDisabled();
  await act(async () => vi.advanceTimersByTime(1000));
  const second = connectionAt(1);
  act(() => second.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(second.viewOnly).toBe(true);
  act(() => first.dispatchEvent(new Event('disconnect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  act(() => second.canvas.dispatchEvent(new Event('contextlost')));
  await act(async () => vi.advanceTimersByTime(2000));
  const third = connectionAt(2);
  act(() => third.dispatchEvent(new Event('connect')));
  act(() => third.canvas.dispatchEvent(new Event('contextlost')));
  expect(screen.getByRole('status')).toHaveTextContent('Restoring the desktop display');
  await act(() => vi.advanceTimersByTimeAsync(3999));
  expect(connections).toHaveLength(3);
  await act(() => vi.advanceTimersByTimeAsync(1));
  const recovered = connectionAt(3);
  act(() => recovered.dispatchEvent(new Event('connect')));
  expect(recovered.viewOnly).toBe(true);
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  view.unmount();
  await act(async () => vi.advanceTimersByTime(30_000));
  expect(connections).toHaveLength(4);
  expect(vi.getTimerCount()).toBe(0);
});

const accepted: StopState = {
  phase: 'stopping',
  withMessage: false,
  since: 0,
  overdue: false,
  delivery: 'pending',
};
const unanswered: StopState = { phase: 'needs_recovery', withMessage: false, action: 'retry' };

it('confirms running takeover and keeps input disabled until the stopped turn is observed', async () => {
  let finish!: () => void;
  const onStop = vi.fn(
    () =>
      new Promise<StopRequestResult>((resolve) => {
        finish = () => resolve('requested');
      }),
  );
  let stop: StopState = { phase: 'ready' };
  const draw = (running: boolean, runId?: string) => (
    <DesktopPanel
      runtimeReady
      embedded
      agentId="agt_demo"
      running={running}
      runId={runId}
      onStop={onStop}
      stop={stop}
      onClose={vi.fn()}
    />
  );
  const view = render(draw(true, 'run-1'));
  await waitFor(() => expect(connections).toHaveLength(1));
  const connection = connectionAt(0);
  act(() => connection.dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
  expect(screen.getByText("Taking control stops the Agent's current turn")).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(onStop).not.toHaveBeenCalled();
  expect(connection.viewOnly).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
  fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' }));
  expect(onStop).toHaveBeenCalledOnce();
  expect(connection.viewOnly).toBe(true);
  stop = accepted;
  view.rerender(draw(true, 'run-1'));
  await act(async () => finish());
  expect(connection.viewOnly).toBe(true);
  expect(screen.getByText('Waiting for the Agent to stop…')).toBeVisible();
  stop = { phase: 'unavailable', reason: 'idle' };
  view.rerender(draw(false));
  expect(connection.viewOnly).toBe(false);
  view.rerender(draw(true, 'run-2'));
  expect(connection.viewOnly).toBe(true);
});

it.each([
  ['accepted', accepted, 'status', 'Waiting for the Agent to stop…', true],
  [
    'over',
    { phase: 'ready' },
    'status',
    'The Agent’s turn has ended. Waiting for its final update…',
    true,
  ],
  [
    'waiting',
    { ...unanswered, retryAt: Date.UTC(2126, 8, 16, 1, 2, 3) },
    'alert',
    'The server is busy, so the reply was not stopped. Try again after ',
    false,
  ],
  [
    'unconfirmed',
    unanswered,
    'alert',
    'We couldn’t confirm the reply stopped. Please try again.',
    false,
  ],
  ['undelivered', { phase: 'failed' }, 'alert', 'The Stop request could not be delivered.', false],
] as const satisfies readonly (readonly [string, StopState, string, string, boolean])[])(
  'explains takeover outcome %s and grants control only after the Agent stopped',
  async (outcome, stop, role, text, granted) => {
    const onStop = vi.fn(async (): Promise<StopRequestResult> =>
      outcome === 'over' ? 'over' : 'requested',
    );
    const draw = (running: boolean) => (
      <DesktopPanel
        runtimeReady
        embedded
        agentId="agt_demo"
        running={running}
        runId={running ? 'one' : undefined}
        onStop={onStop}
        stop={running ? stop : { phase: 'unavailable', reason: 'idle' }}
        onClose={vi.fn()}
      />
    );
    const view = render(draw(true));
    await waitFor(() => expect(connections).toHaveLength(1));
    act(() => connectionAt(0).dispatchEvent(new Event('connect')));
    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' }));
    const message = await screen.findByText((content) => content.startsWith(text));
    expect(message).toHaveAttribute('role', role);
    if (outcome !== 'accepted')
      expect(screen.queryByText('Waiting for the Agent to stop…')).toBeNull();
    if (outcome === 'waiting') expect(message).toHaveTextContent('01:02:03 UTC');
    expect(connectionAt(0).viewOnly).toBe(true);
    const takeControl = screen.getByRole('button', { name: 'Take control' });
    if (granted) expect(takeControl).toBeDisabled();
    else expect(takeControl).toBeEnabled();
    view.rerender(draw(false));
    expect(connectionAt(0).viewOnly).toBe(!granted);
  },
);

const undelivered = 'The Stop request could not be delivered.';
const waitingForEnd = 'Waiting for the Agent to stop…';

it.each([
  ['its message was not delivered', { phase: 'ready' }, undelivered],
  [
    'the owner lost access',
    { phase: 'unavailable', reason: 'denied' },
    'Only the owner can stop this response.',
  ],
  ['the access is being checked', { phase: 'unavailable', reason: 'checking-access' }, undefined],
] as const satisfies readonly (readonly [string, StopState, string | undefined])[])(
  'never holds the dialog open for an answered takeover when %s',
  async (_, next, error) => {
    const onStop = vi.fn(async (): Promise<StopRequestResult> => 'requested');
    const draw = (stop: StopState) => (
      <DesktopPanel
        runtimeReady
        embedded
        agentId="agt_demo"
        running
        runId="one"
        onStop={onStop}
        stop={stop}
        onClose={vi.fn()}
      />
    );
    const view = render(draw({ ...accepted, withMessage: true }));
    await waitFor(() => expect(connections).toHaveLength(1));
    act(() => connectionAt(0).dispatchEvent(new Event('connect')));
    const takeControl = screen.getByRole('button', { name: 'Take control' });
    fireEvent.click(takeControl);
    await act(async () =>
      fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' })),
    );
    expect(screen.getByText(waitingForEnd)).toBeVisible();
    view.rerender(draw(next));
    expect(screen.queryByRole('dialog')).toBeNull();
    if (error === undefined) {
      expect(screen.getByText(waitingForEnd)).toBeVisible();
      expect(takeControl).toBeDisabled();
    } else {
      expect(screen.getByRole('alert')).toHaveTextContent(error);
      expect(screen.queryByText(waitingForEnd)).toBeNull();
      expect(takeControl).toBeEnabled();
    }
    expect(connectionAt(0).viewOnly).toBe(true);
    expect(onStop).toHaveBeenCalledOnce();
  },
);

it('leaves the next Stop to the person when the message that carried the first one is lost', async () => {
  sessionStorage.clear();
  const h = harness();
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  h.command.mockImplementation(async () => json(queuedStatus()));
  let agent!: ReturnType<typeof useAgentController>;
  function View() {
    agent = useAgentController(h.client, 'agt_1', { viewerId: 'alice' });
    const { state } = agent;
    const runId = state.status === 'ready' ? state.conversation.activeRunId : undefined;
    return (
      <DesktopPanel
        runtimeReady
        embedded
        agentId="agt_1"
        running={runId !== undefined}
        runId={runId}
        onStop={agent.interruptForControl}
        stop={agent.stop}
        onClose={vi.fn()}
      />
    );
  }
  render(<View />);
  await waitFor(() => expect(agent.inputAvailability.allowed).toBe(true));
  await waitFor(() => expect(connections).toHaveLength(1));
  act(() => connectionAt(0).dispatchEvent(new Event('connect')));
  vi.useFakeTimers();
  await act(async () => {
    await interruptWith(agent.messages, 'Do this first');
    await vi.advanceTimersByTimeAsync(0);
  });
  expect(agent.stop).toMatchObject({ phase: 'stopping', withMessage: true });
  const takeControl = screen.getByRole('button', { name: 'Take control' });
  const takeOver = async () => {
    fireEvent.click(takeControl);
    await act(async () =>
      fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' })),
    );
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByText(waitingForEnd)).toBeVisible();
  };
  await takeOver();
  expect(h.control).not.toHaveBeenCalled();

  h.command.mockImplementation(async () =>
    json({
      ...commandStatus(null),
      status: 'failed',
      failure: 'runtime_lost',
      delivery: 'runtime_lost',
    }),
  );
  await act(() => vi.advanceTimersByTimeAsync(3_000));
  expect(screen.getByText(undelivered)).toBeVisible();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(takeControl).toBeEnabled();
  expect(h.control).not.toHaveBeenCalled();

  // The Stop of the person is a new command, and it still waits.
  const { receipt } = commandStatus(null);
  const second = queuedStatus({
    ...commandStatus(null),
    receipt: { ...receipt, command_id: 'cmd_second' },
  });
  h.control.mockImplementation(async (responseId, init) =>
    json({ ...controlReceipt(responseId, JSON.parse(String(init?.body))), control: second }, 202),
  );
  const answer = h.fetch.getMockImplementation()!;
  h.fetch.mockImplementation(async (input, init) =>
    String(input) === '/api/v2/commands/cmd_second' ? json(second) : answer(input, init),
  );
  await takeOver();
  expect(h.control).toHaveBeenCalledOnce();
  expect(agent.stop).toMatchObject({ phase: 'stopping', withMessage: false });
  expect(connectionAt(0).viewOnly).toBe(true);
});

it('reports stop failure without granting desktop input', async () => {
  const onStop = vi.fn().mockRejectedValue(new Error('Stop denied'));
  render(
    <DesktopPanel
      runtimeReady
      embedded
      agentId="agt_demo"
      running
      runId="one"
      onStop={onStop}
      onClose={vi.fn()}
    />,
  );
  await waitFor(() => expect(connections).toHaveLength(1));
  act(() => connectionAt(0).dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
  fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Stop denied');
  expect(connectionAt(0).viewOnly).toBe(true);
});

it('never grants a stale takeover after a different turn starts', async () => {
  let finish!: () => void;
  const onStop = vi.fn(
    () =>
      new Promise<StopRequestResult>((resolve) => {
        finish = () => resolve('requested');
      }),
  );
  const draw = (runId: string) => (
    <DesktopPanel
      runtimeReady
      embedded
      agentId="agt_demo"
      running
      runId={runId}
      onStop={onStop}
      onClose={vi.fn()}
    />
  );
  const view = render(draw('one'));
  await waitFor(() => expect(connections).toHaveLength(1));
  act(() => connectionAt(0).dispatchEvent(new Event('connect')));
  fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
  fireEvent.click(screen.getByRole('button', { name: 'Stop Agent and take control' }));
  view.rerender(draw('two'));
  await act(async () => finish());
  expect(connectionAt(0).viewOnly).toBe(true);
  expect(screen.getByRole('alert')).toHaveTextContent('A new Agent turn started');
});

it('honors discovery Retry-After through manual retry and visibility, with one stream', async () => {
  vi.useFakeTimers();
  const sdk = createClient({ baseUrl: 'https://fixture.invalid' });
  const discover = vi
    .spyOn(sdk.agents, 'desktop')
    .mockRejectedValueOnce(new ApiError(429, 'Busy', 'rate_limited', undefined, 20_000))
    .mockResolvedValue({ websocket_url: '/api/v1/agents/agt_demo/desktop/ws' });
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const view = render(
    <CmaClientProvider client={agentClient({ resourceViews: sdk })}>
      <DesktopPanel runtimeReady agentId="agt_demo" running={false} onClose={vi.fn()} />
    </CmaClientProvider>,
  );
  await act(async () => {});
  expect(connections).toHaveLength(0);
  fireEvent.click(screen.getByRole('button', { name: 'Reconnect' }));
  await act(() => vi.advanceTimersByTimeAsync(19_999));
  expect(discover).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(true);
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(discover).toHaveBeenCalledTimes(1);
  hidden.mockReturnValue(false);
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  await act(async () => {});
  expect(discover).toHaveBeenCalledTimes(2);
  expect(connections).toHaveLength(1);
  const connection = connectionAt(0);
  act(() => connection.dispatchEvent(new Event('connect')));
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  expect(connection.viewOnly).toBe(true);
  hidden.mockReturnValue(true);
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  expect(connection.disconnect).toHaveBeenCalledOnce();
  view.unmount();
  expect(vi.getTimerCount()).toBe(0);
});
