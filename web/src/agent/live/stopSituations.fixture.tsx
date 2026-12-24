import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { CmaClientProvider } from '../../api/context';
import type { AgentDetail, AgentLiveEvent } from '../../api/types';
import { AGENT_DETAIL } from '../../test/agent';
import { mockConnectedAccount } from '../../test/connectedAccounts';
import { sandboxFixture } from '../../test/hierarchy';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { binding, harness, item, json, page } from '../transport/controller.fixture';
import { commandStatus, controlReceipt, observation } from '../transport/controls.fixture';
import { deferred } from '../transport/load.test.fixture';
import type { RecoveryPolicy } from '../transport/requestRecovery';

type Harness = ReturnType<typeof harness>;

export const VIEWER = 'alice';
const STARTED_AT = Date.parse('2026-09-16T00:00:00Z');
const RESPONSE = '/api/v2/agents/agt_1/responses/resp_1';
const next = { response_id: 'resp_2', command_id: 'cmd_2', turn_sequence: 3 };

const legacyTurn = {
  turnSequence: 1,
  startedAt: '2026-09-16T00:00:00Z',
  ownerMessage: 'Inspect this repository.',
  agentMessages: [],
  messages: [],
  outcome: { type: 'active' },
};

/** What a person sees and hears about Stop, read from the rendered page only. */
export interface StopScreen {
  /** The header's status word. */
  readonly header: string;
  /** The composer's Stop button and its accessible description. */
  readonly button: string;
  readonly describedAs?: string;
  /** Every other button that belongs to Stop. */
  readonly actions: readonly string[];
  /** Every status line and alert on the page, `(quiet)` when only a screen reader gets it. */
  readonly status: readonly string[];
}

export interface StopRequest {
  readonly after: number;
  readonly request: string;
  readonly key?: string;
  readonly body?: unknown;
}

function name(button: HTMLElement) {
  const label = button.getAttribute('aria-label') ?? button.textContent;
  return (button as HTMLButtonElement).disabled ? `${label} (disabled)` : label;
}

function describe(element: HTMLElement) {
  const ids = element.getAttribute('aria-describedby')?.split(' ') ?? [];
  const text = ids.map((id) => document.getElementById(id)?.textContent).join(' ');
  return text || undefined;
}

export function stopScreen(): StopScreen {
  const stop = screen.queryByRole('button', { name: /^Stop(ping)? response$/ });
  const banner = screen.queryByRole('banner');
  const header = banner?.querySelector('.agent-toolbar__status');
  return {
    header: (header?.textContent ?? '').split(/\d|Sandbox|Read only/)[0]!,
    button: stop ? name(stop) : 'absent',
    describedAs: stop ? describe(stop) : undefined,
    actions: screen
      .queryAllByRole('button', { name: /^(Check status|Try stopping again|Recover pending)/ })
      .map(name),
    status: [...document.querySelectorAll<HTMLElement>('[role="status"], [role="alert"]')]
      .filter((row) => !banner?.contains(row) && row.textContent)
      // The Sandbox observation has its own line, which Stop never changes.
      .filter((row) => !row.textContent.startsWith('Checking Sandbox status'))
      .map((row) => `${row.textContent}${row.closest('.sr-only') ? ' (quiet)' : ''}`),
  };
}

export function refusal(status: number, code: string, retryAfter?: number) {
  const response = json(
    { error: { type: 'server_error', code, message: 'Refused by the fixture', param: null } },
    status,
  );
  if (retryAfter !== undefined) response.headers.set('Retry-After', String(retryAfter));
  return response;
}

async function named(response: Response, command: number) {
  if (command === 1) return response;
  const text = await response.text();
  return new Response(text.replaceAll('"cmd_control"', `"cmd_control_${command}"`), response);
}

/** Reads that every open conversation makes, with or without a Stop, are left out. */
function inWords({ request, key, body }: StopRequest): string[] {
  const { expected_agent_revision: revision } = (body ?? {}) as Record<string, unknown>;
  if (request.startsWith('GET /api/v2/commands/cmd_control')) return ['read the delivery'];
  switch (request) {
    case `GET ${RESPONSE}/controls`:
      return ['read the response'];
    case `POST ${RESPONSE}/controls`:
      return [`stop, ${key}, revision ${revision}`];
    case `POST ${RESPONSE}/controls/lookup`:
      return [`look up ${key}`];
    case `POST ${RESPONSE}/interrupt`:
      return [`stop and send, ${key}`];
    case 'GET /api/v1/resource-access/agent/agt_1':
      return ['check permission'];
    case 'interruptAgent':
      return [`stop (older protocol), ${key}`];
    case 'readAgent':
      return ['reload the conversation'];
    default:
      return [];
  }
}

/** `rechecking` is the short check when a person returns to an open tab. */
export type Access = 'granted' | 'checking' | 'rechecking' | 'other-owner';

export interface StageOptions {
  readonly protocol?: 'v2' | 'v1';
  readonly recovery?: RecoveryPolicy;
  readonly detail?: Partial<AgentDetail>;
  /** Server answers that the first load already meets. */
  readonly before?: (h: Harness) => void;
}

/** One open conversation, driven through the server's answers and the page's own buttons. */
export async function openStage(options: StageOptions = {}) {
  vi.useFakeTimers({ now: STARTED_AT });
  mockConnectedAccount(VIEWER);
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  // Polls and retries add jitter. Without it two runs send at the same times.
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const h = harness(undefined, options.recovery);
  const legacy = options.protocol === 'v1';
  if (legacy) h.eligibility.mockResolvedValue(json({}, 404));
  const started = item(1, { type: 'turn_started', turn_sequence: 1 }, binding);
  h.snapshot.mockImplementation(async () => json(page([started], 1)));
  options.before?.(h);

  const requests: StopRequest[] = [];
  const keys = new Map<string, string>();
  const record = (request: string, key?: string | null, body?: unknown) => {
    if (key && !keys.has(key)) keys.set(key, `key-${keys.size + 1}`);
    requests.push({
      after: Date.now() - STARTED_AT,
      request,
      ...(key ? { key: keys.get(key) } : {}),
      ...(body === undefined ? {} : { body }),
    });
  };
  const answer = h.fetch.getMockImplementation()!;
  const commands: string[] = [];
  h.fetch.mockImplementation(async (input, init) => {
    const key = new Headers(init?.headers).get('Idempotency-Key');
    record(
      `${init?.method ?? 'GET'} ${String(input)}`,
      key,
      typeof init?.body === 'string' ? JSON.parse(init.body) : undefined,
    );
    // The shared harness knows one accepted command. Here each request has its own.
    const read = /^\/api\/v2\/commands\/cmd_control_(\d+)$/.exec(String(input))?.[1];
    if (read) return named(await answer('/api/v2/commands/cmd_control', init), Number(read));
    const response = await answer(input, init);
    if (!key || !response.ok || !String(input).startsWith(RESPONSE)) return response;
    if (!commands.includes(key)) commands.push(key);
    return named(response, commands.indexOf(key) + 1);
  });

  const currentUser = h.currentUser.getMockImplementation()!;
  h.currentUser.mockImplementation(async (...args) => {
    record('account check');
    return currentUser(...args);
  });

  const owner = { current: VIEWER };
  const interruptAgent = vi.fn(async () => {});
  const legacyEvents: { current?: (event: AgentLiveEvent) => unknown } = {};
  const readAgent = vi.fn(async () => ({ ...AGENT_DETAIL, ...options.detail }));
  const client: CmaWebClient = {
    ...h.client,
    readAgent,
    readSandbox: async () => ({ ...sandboxFixture(), owner: owner.current }),
    interruptAgent: async (_id, request) => {
      record('interruptAgent', request.idempotencyKey);
      return interruptAgent();
    },
    readAgentTranscript: async () => ({ agentId: 'agt_1', throughSeq: 1, turns: [legacyTurn] }),
    readAgentEvents: async () => ({ items: [] }),
    replayAgent: async (_id, request) => {
      legacyEvents.current = request.onEvent;
      return new Promise<void>((resolve) => {
        request.signal?.addEventListener('abort', () => resolve(), { once: true });
      });
    },
  };
  for (const read of ['readAgent', 'readWorkspace', 'readSandbox'] as const) {
    const original = client[read] as (...args: unknown[]) => Promise<unknown>;
    Object.assign(client, {
      [read]: (...args: unknown[]) => {
        record(read);
        return original(...args);
      },
    });
  }

  function View({ access }: { readonly access: Access }) {
    const checking = access === 'checking' || access === 'rechecking';
    const controller = useAgentController(client, 'agt_1', {
      viewerId: VIEWER,
      suspended: checking,
    });
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId="agt_1"
          viewerId={VIEWER}
          accessAuthorized={!checking}
          accessUncertain={checking}
          recheckingDeliveries={access === 'rechecking'}
          lifecycleClient={client}
          controller={controller}
          onNavigate={() => {}}
        />
      </CmaClientProvider>
    );
  }

  const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
  let access: Access = 'granted';
  let view = render(<View access={access} />);
  await settle();

  return {
    h,
    client,
    requests,
    settle,
    readAgent,
    interruptAgent,
    /** What the page asked of the server about this response since `from`, in plain words. */
    sent: (from = 0) => requests.slice(from).flatMap(inWords),
    legacyEvent: (event: AgentLiveEvent) => act(async () => legacyEvents.current?.(event)),
    async wait(ms: number) {
      await act(() => h.advanceWithHeartbeats(ms));
    },
    async press(label: string | RegExp = 'Stop response') {
      await act(async () => fireEvent.click(screen.getByRole('button', { name: label })));
      await settle();
    },
    async setAccess(value: Access) {
      access = value;
      if (value === 'other-owner') owner.current = 'someone-else';
      view.rerender(<View access={access} />);
      await settle();
    },
    async reopen() {
      view.unmount();
      await settle();
      view = render(<View access={access} />);
      await settle();
    },
    close: () => view.unmount(),
    async end(type: 'turn_completed' | 'turn_cancelled' | 'turn_failed' = 'turn_cancelled') {
      const failure = { class: 'runtime', detail: 'Synthetic failure' };
      await act(async () =>
        h.durable(2, { type, turn_sequence: 1, ...(type === 'turn_failed' ? { failure } : {}) }),
      );
      // The activity row leaves with a short animation.
      await settle(1000);
    },
    async chooseInterrupt(text: string) {
      fireEvent.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
      fireEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
      fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
        target: { value: text },
      });
      await settle();
    },
    async startNext() {
      h.observe.mockImplementation(async (id) => json(observation(id, 3, 12, next.command_id)));
      await act(async () => h.durable(3, { type: 'turn_started', turn_sequence: 3 }, next));
      await settle();
    },
    openActivity: () =>
      act(async () =>
        fireEvent.click(
          within(screen.getByLabelText('What the agent is working through')).getByRole('button', {
            name: 'View activity',
          }),
        ),
      ),
  };
}

export type Stage = Awaited<ReturnType<typeof openStage>>;

/** Server answers that a Stop can meet. */
export const server = {
  neverAnswers: (h: Harness) => h.control.mockReturnValueOnce(deferred<Response>().promise),
  neverObserves: (h: Harness) => h.observe.mockReturnValue(deferred<Response>().promise),
  neverLooksUp: (h: Harness) => h.controlLookup.mockReturnValue(deferred<Response>().promise),
  stillDelivering: (h: Harness) =>
    h.command.mockImplementation(async () =>
      json({
        ...commandStatus(null),
        status: 'queued',
        turn_sequence: null,
        observed_cursor: null,
        delivery: null,
      }),
    ),
  deliveryFailed: (h: Harness) =>
    h.command.mockImplementation(async () =>
      json({
        ...commandStatus(null),
        status: 'failed',
        failure: 'runtime_lost',
        delivery: 'runtime_lost',
      }),
    ),
  refuses: (h: Harness, status: number, code: string, retryAfter?: number) =>
    h.control.mockImplementation(async () => refusal(status, code, retryAfter)),
  loses: (h: Harness) => h.control.mockRejectedValueOnce(new TypeError('connection closed')),
  admitted: (h: Harness) =>
    h.controlLookup.mockImplementation(async (responseId, init) =>
      json({
        state: 'admitted',
        control: controlReceipt(responseId, JSON.parse(String(init?.body))),
      }),
    ),
  lookupOff: (h: Harness) =>
    h.controlLookup.mockImplementation(async () => refusal(404, 'not_found')),
  lookupFails: (h: Harness) =>
    h.controlLookup.mockImplementation(async () => refusal(500, 'internal_error')),
  observes: (h: Harness, change: Partial<ReturnType<typeof observation>>) =>
    h.observe.mockImplementation(async (responseId) =>
      json({ ...observation(responseId), ...change }),
    ),
};
