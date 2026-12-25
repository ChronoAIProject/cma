import { ApiError, createClient, TransportError } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import type { AgentDetail, AgentLiveEvent, AgentTranscript, SandboxDetail } from '../../api/types';
import { AGENT_DETAIL, AGENT_USAGE, agentClient } from '../../test/agent';
import { tabStorage } from '../../state/persisted';
import { sandboxFixture, workspaceFixture } from '../../test/hierarchy';
import { taskExperience } from '../../test/taskExperience';
import { createAgentTransport } from '../transport/client';
import { at, cursor, incarnation, item, json } from '../transport/controller.fixture';
import {
  commandStatus,
  controlReceipt,
  interruptionReceipt,
  observation,
} from '../transport/controls.fixture';
import { queuedReceipt } from '../transport/queued.fixture';
import type { RecoveryPolicy } from '../transport/requestRecovery';

export const VIEWER = 'alice';
export const STARTED_AT = Date.parse(at);

type CommandState =
  | 'queued'
  | 'running'
  /** It was handed to the Agent, and the server stopped with it until somebody has looked at it. */
  | 'parked'
  | 'completed'
  | 'cancelled'
  | 'expired'
  | 'revoked'
  | 'lost';

/** One message the service admitted. Within one sign-in a key names one of these. */
interface Admitted {
  readonly number: number;
  readonly at: number;
  readonly signIn: number;
  readonly agent: string;
  readonly key: string;
  /** Its request had this text. An edit changes `text` only. */
  readonly sent: string;
  text: string;
  state: CommandState;
  /** Raised by every change, also by a start or an end. */
  revision: number;
  turn?: number;
}

/** What happens to the next message request: whether it is admitted, and what the browser hears. */
export type Answer =
  | { readonly admitted: boolean; readonly heard: 'receipt' | 'nothing' | 'connection lost' }
  /** A promise is an answer that is still on its way. */
  | { readonly admitted: boolean; readonly heard: Response | Promise<Response> };

export interface Sent {
  readonly after: number;
  readonly request: string;
  readonly key?: string;
  readonly body?: Record<string, unknown>;
}

export function refusal(status: number, code: string, retryAfter?: number) {
  const response = json(
    { error: { type: 'server_error', code, message: 'Refused by the fixture', param: null } },
    status,
  );
  if (retryAfter !== undefined) response.headers.set('Retry-After', String(retryAfter));
  return response;
}

/** The same refusal in the words of the first version of the API. */
async function problem(refused: Response) {
  const { error } = (await refused.json()) as { error: { code: string; message: string } };
  const { status, headers } = refused;
  const body = { type: 'about:blank', title: 'Refused', status, code: error.code };
  return new Response(JSON.stringify({ ...body, detail: error.message }), { status, headers });
}

const never = () => new Promise<Response>(() => {});
const lost = () => Promise.reject(new TypeError('connection closed'));
/** The same after the client has read it. */
const closed = () => new TransportError('cannot reach the control plane');
const unreachable = () => Promise.reject(closed());

/** Both lists of the server have at most this many rows on a page, and by default as many. */
const PAGE = 4;

/** The rows after the given admission order, and the order of the last one if there are more. */
function page(rows: readonly Admitted[], url: URL) {
  const after = Number(url.searchParams.get('after') ?? 0);
  const left = rows.filter(({ number }) => number > after);
  const data = left.slice(0, Number(url.searchParams.get('limit') ?? PAGE));
  return { data, next: left.length > data.length ? data.at(-1)!.number : null };
}

const answerTo = ({ text }: Admitted) => `Answer to ${text}`;

const id = (kind: 'cmd' | 'resp', { number }: Admitted) => `${kind}_${number}`;

function workspaceWithBothAgents() {
  const workspace = workspaceFixture();
  const second = { id: 'agt_2', worktreeId: 'wkt_2' };
  return {
    ...workspace,
    worktreeCount: 2,
    agentCount: 2,
    worktrees: [
      ...workspace.worktrees,
      { ...workspace.worktrees[0]!, id: second.worktreeId, agentId: second.id },
    ],
    agents: [...workspace.agents, { ...workspace.agents[0]!, ...second }],
  };
}

/** One Agent's recorded events. A page that opens later reads the same history. */
class History {
  readonly items: ReturnType<typeof item>[] = [];
  /** Each open stream with the position after which it was asked to start. */
  readonly listeners = new Map<ReadableStreamDefaultController<Uint8Array>, number>();

  constructor(private readonly agent: string) {}

  add(kind: unknown, binding: unknown = null, messageCommandId?: string) {
    const row = {
      ...item(this.items.length + 1, kind, binding),
      ...(messageCommandId ? { message_command_id: messageCommandId } : {}),
    };
    this.items.push(row);
    for (const [listener, after] of this.listeners) {
      // The server never sends what came before that position.
      if (row.sequence <= after)
        throw new Error(`The stream starts after ${after}, so it cannot bring ${row.sequence}.`);
      this.write(listener, row);
    }
  }

  /** The server closes a stream that does not follow at the recorded end. */
  open(after: number, follow: boolean) {
    let own: ReadableStreamDefaultController<Uint8Array>;
    return new Response(
      new ReadableStream<Uint8Array>({
        start: (controller) => {
          own = controller;
          for (const row of this.items) if (row.sequence > after) this.write(controller, row);
          if (follow) this.listeners.set(controller, after);
          else controller.close();
        },
        cancel: () => void this.listeners.delete(own),
      }),
      { headers: { 'content-type': 'text/event-stream' } },
    );
  }

  heartbeat() {
    for (const listener of this.listeners.keys())
      listener.enqueue(new TextEncoder().encode(':\n\n'));
  }

  page() {
    return {
      object: 'cma.agent.event_page',
      schema_version: 1,
      agent_id: this.agent,
      incarnation,
      through_cursor: cursor(this.items.length),
      items: this.items,
      next_page_cursor: null,
    };
  }

  private write(
    listener: ReadableStreamDefaultController<Uint8Array>,
    row: ReturnType<typeof item>,
  ) {
    const data = JSON.stringify({ ...row, agent_id: this.agent, incarnation });
    listener.enqueue(
      new TextEncoder().encode(`id: ${row.cursor}\nevent: cma.agent.event\ndata: ${data}\n\n`),
    );
  }
}

type Turn = AgentTranscript['turns'][number];

export interface RecordedEvent {
  readonly sequence: number;
  readonly appended_at: string;
  readonly kind: unknown;
  readonly message_command_id?: string;
}

/**
 * `GET /api/v1/agents/{id}/transcript`, folded from the recorded events as the server does it
 * (`AgentTranscriptFold`, then `public_transcript`). A turn is in it from its start:
 *
 * | Turn                                 | Recorded as        | Outcome in the transcript     |
 * |--------------------------------------|--------------------|-------------------------------|
 * | running                              | `TurnStarted`      | `active`                      |
 * | waiting for an approval              | (another event)    | `active`, without the reason  |
 * | completed                            | `TurnCompleted`    | `completed`, `at`             |
 * | failed                               | `TurnFailed`       | `failed`, `at`, `failure`     |
 * | stopped, lost, or given up for a     | `TurnInterrupted`  | `interrupted`, `at`: the same |
 * | message that interrupts              |                    | for all of them               |
 *
 * - A message without a turn is not in it: one that waits, was removed, expired or was refused.
 * - `through_seq` is the last event of the Agent, not the end of the last turn.
 * - The message that started the turn names its command. One that joined the turn later does not.
 * - A visitor learns no command at all (`shared_transcript`). Everything else is the same, also the
 *   `failure`, whose text is made safe for both (`sanitize_agent_transcript`).
 * - Not built here: `retained_output`, which both get when a turn failed because the history is full.
 */
export function transcript(
  agent: string,
  events: { readonly items: readonly RecordedEvent[] },
  shared: boolean,
): AgentTranscript {
  const turns: (Omit<Turn, 'outcome' | 'messages'> & {
    outcome: Turn['outcome'];
    messages: Turn['messages'][number][];
    agentMessages: string[];
  })[] = [];
  for (const row of events.items) {
    const kind = row.kind as { type: string; role?: 'user' | 'assistant'; content?: string };
    const turn = turns.at(-1);
    if (kind.type === 'turn_started')
      turns.push({
        turnSequence: row.sequence,
        startedAt: row.appended_at,
        ownerMessage: '',
        agentMessages: [],
        messages: [],
        outcome: { type: 'active' },
      });
    else if (turn && kind.type === 'message') {
      const { role, content } = kind as { role: 'user' | 'assistant'; content: string };
      const first = row.sequence === turn.turnSequence + 1 && role === 'user';
      const command = 'message_command_id' in row ? String(row.message_command_id) : undefined;
      if (first) Object.assign(turn, { ownerMessage: content });
      if (role === 'assistant') turn.agentMessages.push(content);
      turn.messages.push({
        sequence: row.sequence,
        ...(first && command && !shared ? { commandId: command } : {}),
        role,
        content,
        appendedAt: row.appended_at,
      });
    } else if (turn && kind.type in ENDS)
      turn.outcome = {
        type: ENDS[kind.type],
        at: row.appended_at,
        ...('failure' in kind ? { failure: kind.failure } : {}),
      };
  }
  return { agentId: agent, throughSeq: events.items.length, turns };
}

const ENDS: Record<string, string> = {
  turn_completed: 'completed',
  turn_failed: 'failed',
  turn_cancelled: 'interrupted',
};

/**
 * The part of the service that a message meets. It keeps what it admitted, so a test can count
 * what reached the Agent instead of only what the page claims.
 */
export function inputService(protocol: 'v2' | 'v1' = 'v2') {
  const histories = new Map<string, History>();
  const admitted: Admitted[] = [];
  const controls = new Map<string, unknown>();
  const requests: Sent[] = [];
  const keys = new Map<string, string>();
  const answers: Answer[] = [];
  const legacyListeners = new Set<(event: AgentLiveEvent) => unknown>();
  const state = {
    offline: false,
    signIn: 1,
    owner: VIEWER,
    viewer: VIEWER as string | undefined,
    /** Planned answers to the question who is signed in. Without one, `viewer` is. */
    accountChecks: [] as (() => Promise<string | undefined>)[],
    sandbox: sandboxFixture() as SandboxDetail,
    detail: AGENT_DETAIL,
    /** Somebody else's Agent, opened through its own page. */
    shared: false,
    /** Whether the owner still lets this person write to it. */
    mayWrite: true,
    /** Neither the Agent nor its conversation can be read. A number is the status that says so. */
    unreadable: false as boolean | number,
    /** When a message that still waits expires. */
    queueDeadline: at,
    /** Answers to an edit or a removal of a queued message, before the ordinary one. */
    changes: [] as Answer[],
    /** Answers to the question about a command in place of the ordinary one, as long as it is set. */
    status: undefined as (() => Promise<Response>) | undefined,
    /** The same for the question about what waits. */
    list: undefined as (() => Promise<Response>) | undefined,
    /** Nobody gets to read the conversation before this. */
    conversation: undefined as Promise<void> | undefined,
    /** The list of reviews asks one thing more than a status, so it can leave a message out. */
    silentReviews: false,
    /** Answers to "was this key admitted?", before the ordinary one. */
    lookups: [] as (() => Promise<Response>)[],
    interruptions: [] as Answer[],
    /** Answers to Stop, before the ordinary one. */
    stops: [] as Answer[],
    /** What became of the request that stops a response in favour of a message. */
    control: {} as Partial<ReturnType<typeof commandStatus>>,
  };

  const history = (agent: string) => {
    const known = histories.get(agent) ?? new History(agent);
    histories.set(agent, known);
    return known;
  };
  const record = (request: string, key?: string | null, body?: unknown) => {
    if (key && !keys.has(key)) keys.set(key, `key-${keys.size + 1}`);
    requests.push({
      after: Date.now() - STARTED_AT,
      request,
      ...(key ? { key: keys.get(key)! } : {}),
      ...(body === undefined ? {} : { body: body as Record<string, unknown> }),
    });
  };
  const byKey = (key: string) =>
    admitted.find((command) => command.key === key && command.signIn === state.signIn);
  const admit = (agent: string, key: string, text: string) => {
    const known = byKey(key);
    if (known) return known;
    const command: Admitted = {
      number: admitted.length + 1,
      at: Date.now(),
      signIn: state.signIn,
      agent,
      key,
      sent: text,
      text,
      state: 'queued',
      revision: 1,
    };
    admitted.push(command);
    return command;
  };
  const become = (command: Admitted, next: CommandState) => {
    command.state = next;
    command.revision += 1;
  };
  const status = (command: Admitted) => {
    const observed = ['running', 'completed', 'lost'].includes(command.state);
    const lostRun = command.state === 'lost';
    const parked = command.state === 'parked';
    const base = commandStatus(id('resp', command), command.turn ?? 1);
    return {
      ...base,
      receipt: {
        ...base.receipt,
        command_id: id('cmd', command),
        agent_id: command.agent,
        agent_order: command.number,
      },
      status:
        command.state === 'running' || parked
          ? 'in_progress'
          : command.state === 'expired' || command.state === 'revoked' || lostRun
            ? 'failed'
            : command.state,
      queue_deadline: state.queueDeadline,
      turn_sequence: command.turn ?? null,
      observed_cursor: observed ? 1 : null,
      delivery: lostRun
        ? 'runtime_lost'
        : observed
          ? 'execution_observed'
          : parked
            ? 'dispatch_fenced'
            : null,
      // A visitor can read the status, but not this.
      review_required: parked && state.viewer === state.owner,
      failure:
        command.state === 'expired'
          ? 'queue_timeout'
          : command.state === 'revoked'
            ? 'authority_revoked'
            : lostRun
              ? 'runtime_lost'
              : null,
    };
  };
  const hear = async (answer: Answer, receipt: () => Response) => {
    const heard = await answer.heard;
    if (heard instanceof Response) return heard;
    if (heard === 'receipt') return receipt();
    return heard === 'nothing' ? never() : lost();
  };
  const ordinary: Answer = { admitted: true, heard: 'receipt' };
  const receiptOf = (command: Admitted) =>
    new Response(new ReadableStream(), {
      headers: {
        'content-type': 'text/event-stream',
        'x-cma-response-id': id('resp', command),
        'x-cma-command-id': id('cmd', command),
      },
    });

  const message = (agent: string, key: string, body: { input: string }) => {
    const answer = answers.shift() ?? ordinary;
    const known = byKey(key);
    if (known && known.sent !== body.input)
      return Promise.resolve(refusal(422, 'agent_command_key_conflict'));
    const command = answer.admitted ? admit(agent, key, body.input) : known;
    return hear(answer, () => receiptOf(command!));
  };
  /**
   * The page of a shared Agent. This route keeps a key within one sign-in, and for a day after a
   * new one too. It answers a known key with its first answer and never names the command.
   */
  const sharedMessage = (key: string, body: { text: string }) => {
    const answer = answers.shift() ?? ordinary;
    const known = admitted.find(
      (command) =>
        command.key === key &&
        (command.signIn === state.signIn || Date.now() < command.at + 24 * 60 * 60 * 1000),
    );
    if (known && known.sent !== body.text) return problem(refusal(422, 'idempotency_key_reused'));
    if (answer.admitted && !known) admit('agt_1', key, body.text);
    const heard = answer.heard instanceof Response ? problem(answer.heard) : answer.heard;
    return hear({ ...answer, heard }, () => json({ queued: true }, 202));
  };
  const interrupt = (
    agent: string,
    target: string,
    key: string,
    body: Parameters<typeof interruptionReceipt>[1],
  ) => {
    const answer = state.interruptions.shift() ?? ordinary;
    const running = admitted.some((row) => id('resp', row) === target && row.state === 'running');
    if (!running && !byKey(key))
      return Promise.resolve(refusal(409, 'response_interrupt_not_admitted'));
    const command = answer.admitted ? admit(agent, key, body.text) : byKey(key);
    state.control = { turn_sequence: body.turn_sequence, ...state.control };
    return hear(answer, () => {
      const receipt = interruptionReceipt(target, body);
      return json({ ...receipt, response: status(command!) }, 202);
    });
  };
  const stop = (target: string, key: string, body: Parameters<typeof controlReceipt>[1]) => {
    const answer = state.stops.shift() ?? ordinary;
    if (answer.admitted) controls.set(key, controlReceipt(target, body));
    return hear(answer, () => json(controls.get(key), 202));
  };
  const change = (
    target: string,
    kind: 'edit' | 'remove',
    key: string,
    body: { expected_command_revision: number; source_command_id: string; text?: string },
  ) => {
    const answer = state.changes.shift() ?? ordinary;
    const command = admitted.find((row) => id('resp', row) === target)!;
    if (answer.admitted && !controls.has(key)) {
      const names = kind === 'edit' ? 'queued_input' : 'queued_response_cancellation';
      // The message has changed since, so this request can never be admitted any more.
      if (body.expected_command_revision < command.revision)
        return Promise.resolve(refusal(409, `${names}_not_admitted`));
      // It waits no longer. This answer leaves open what became of an earlier attempt.
      if (command.state !== 'queued') return Promise.resolve(refusal(409, `${names}_conflict`));
      if (kind === 'edit') command.text = body.text!;
      become(command, kind === 'edit' ? 'queued' : 'cancelled');
      const receipt = queuedReceipt(target, body);
      controls.set(
        key,
        kind === 'remove'
          ? { ...receipt, response: status(command) }
          : {
              object: 'cma.response.queued_input',
              edit: receipt.cancellation,
              response: status(command),
              target: {
                response_id: target,
                source_command_id: body.source_command_id,
                expected_command_revision: body.expected_command_revision,
              },
              command_revision: command.revision,
              text: command.text,
            },
      );
    }
    return hear(answer, () => json(controls.get(key)));
  };

  const route = async (url: URL, init?: RequestInit): Promise<Response> => {
    const post = init?.method === 'POST';
    const body = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined;
    const key = new Headers(init?.headers).get('Idempotency-Key') ?? '';
    if (url.pathname === '/api/v2/ui/transport')
      return protocol === 'v1'
        ? json({}, 404)
        : json({
            object: 'cma.ui.transport',
            schema_version: 1,
            enabled: true,
            selection: 'new_tabs',
            input: 'responses_v2',
            snapshot_schema: 1,
            event_schema: 1,
            control_schema: 1,
            live_fragments: true,
            snapshot: '/api/v2/agents/{agent_id}/events/snapshot',
            events: '/api/v2/agents/{agent_id}/events',
            controls: '/api/v2/agents/{agent_id}/responses/{response_id}/controls',
            command_status: '/api/v2/commands/{command_id}',
          });
    if (url.pathname.startsWith('/api/v1/resource-access/'))
      return json({
        capabilities: state.shared
          ? ['view_details', 'view_history', ...(state.mayWrite ? ['interact'] : [])]
          : ['operate_agent'],
        revalidate_at: null,
        policy_revision: 1,
      });
    if (url.pathname.endsWith('/channel-usage'))
      return json({
        agent_id: 'agt_1',
        channel_usage: {
          active: false,
          has_history: false,
          first_used_at: null,
          last_used_at: null,
        },
      });
    if (url.pathname.endsWith('/input')) return sharedMessage(key, body);
    if (url.pathname === '/api/v1/agui/run/receipt') {
      const known = byKey(key);
      return json(
        known
          ? {
              threadId: known.agent,
              runId: known.turn?.toString() ?? null,
              status: status(known).status,
            }
          : null,
      );
    }
    const command = /^\/api\/v2\/commands\/cmd_(\w+)$/.exec(url.pathname)?.[1];
    if (command !== undefined) {
      if (state.status) return state.status();
      const known = admitted.find(({ number }) => String(number) === command);
      return json(known ? status(known) : { ...commandStatus(null, 1, true), ...state.control });
    }
    const agent = /^\/api\/v2\/agents\/([^/]+)\//.exec(url.pathname)?.[1];
    if (agent === undefined) return refusal(404, 'not_found');
    const path = url.pathname.slice(`/api/v2/agents/${agent}/`.length);
    const target = /^responses\/([^/]+)\/(.+)$/.exec(path);
    if (path === 'events/head' || (state.unreadable && path.startsWith('events')))
      return refusal(503, 'agent_read_unavailable');
    if (path === 'events/snapshot') {
      await state.conversation;
      return json(history(agent).page());
    }
    if (path === 'events') {
      const after = Number(url.searchParams.get('after_cursor')?.split('.').at(-1));
      return history(agent).open(after, url.searchParams.get('follow') !== 'false');
    }
    const ofAgent = (wanted: CommandState) =>
      admitted.filter((row) => row.agent === agent && row.state === wanted);
    if (path === 'command-reviews') {
      if (state.viewer !== state.owner) return refusal(404, 'response_not_found');
      const { data, next } = page(state.silentReviews ? [] : ofAgent('parked'), url);
      return json({
        object: 'cma.agent.command_reviews',
        agent_id: agent,
        data: data.map((row) => ({
          command_id: id('cmd', row),
          response_id: id('resp', row),
          status: status(row).status,
          delivery: status(row).delivery,
          review_required: true,
        })),
        next_after: next === null ? null : String(next),
      });
    }
    if (path === 'queued-inputs') {
      if (state.list) return state.list();
      const { data, next } = page(ofAgent('queued'), url);
      return json({
        object: 'cma.agent.queued_inputs',
        agent_id: agent,
        next_after: next,
        data: data.map((row) => ({
          response: status(row),
          command_revision: row.revision,
          text: row.text,
          editable: true,
        })),
      });
    }
    if (path === 'responses' && post) return message(agent, key, body);
    if (path === 'responses/receipt') {
      const planned = state.lookups.shift();
      if (planned) return planned();
      const known = byKey(key);
      return json(known ? status(known) : null);
    }
    if (target?.[2] === 'controls' && !post) {
      const running = admitted.find((row) => id('resp', row) === target[1])!;
      return json({
        ...observation(target[1], running.turn, 10, id('cmd', running)),
        target_active: running.state === 'running',
      });
    }
    if (target?.[2] === 'controls') return stop(target[1]!, key, body);
    if (target?.[2] === 'controls/lookup') {
      const control = controls.get(key);
      return json(control ? { state: 'admitted', control } : { state: 'unknown' });
    }
    if (target?.[2] === 'interrupt') return interrupt(agent, target[1]!, key, body);
    if (target?.[2] === 'queued-input') return change(target[1]!, 'edit', key, body);
    if (target?.[2] === 'queued-cancellation') return change(target[1]!, 'remove', key, body);
    return refusal(404, 'not_found');
  };

  /** What the present page has under way. When a page goes away, the browser lets all of it fail. */
  let visit = new AbortController();
  const whileOpen = <T>(request: () => Promise<T>, error = new TypeError('Failed to fetch')) => {
    const { signal } = visit;
    return new Promise<T>((resolve, reject) => {
      const fail = () => reject(error);
      if (signal.aborted) return fail();
      signal.addEventListener('abort', fail, { once: true });
      request().then(resolve, reject);
    });
  };
  const fetch = (input: RequestInfo | URL, init?: RequestInit) => {
    const { signal } = visit;
    return whileOpen(async () => {
      const response = await reply(input, init);
      if (!response.headers.get('content-type')?.includes('event-stream')) return response;
      return new Response(response.body!.pipeThrough(new TransformStream(), { signal }), response);
    });
  };
  const reply = async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input), 'https://cma.test');
    record(
      `${init?.method ?? 'GET'} ${url.pathname}`,
      new Headers(init?.headers).get('Idempotency-Key'),
      typeof init?.body === 'string' ? JSON.parse(init.body) : undefined,
    );
    if (state.offline) return lost();
    return route(url, init);
  };

  /** A page load. Everything the previous page kept in memory is gone. */
  const connect = (recovery?: RecoveryPolicy): CmaWebClient => {
    visit = new AbortController();
    const sdk = createClient({ fetch });
    const online = <T>(value: () => T) =>
      whileOpen(async () => (state.offline ? unreachable() : value()) as Promise<T>, closed());
    const requireReadable = () => {
      const { unreadable } = state;
      if (unreadable)
        throw new ApiError(unreadable === true ? 503 : unreadable, 'Refused by the fixture');
    };
    return agentClient({
      ...(state.shared
        ? {
            resourceViews: sdk,
            readAgentProvenance: async (id) => ({
              agent_id: id,
              created_at: at,
              creation_origin: 'manual',
            }),
          }
        : {}),
      taskExperience: taskExperience(VIEWER),
      agentTransport: createAgentTransport(sdk, {
        storage: tabStorage(),
        currentUser: () =>
          whileOpen(() => state.accountChecks.shift()?.() ?? online(() => state.viewer), closed()),
        recovery,
      }),
      readAgent: (agent) =>
        online((): AgentDetail => {
          requireReadable();
          return {
            ...state.detail,
            id: agent,
            worktree: {
              ...state.detail.worktree,
              agentId: agent,
              ...(agent === 'agt_2' ? { id: 'wkt_2' } : {}),
            },
          };
        }),
      readSandbox: () => online(() => ({ ...state.sandbox, owner: state.owner })),
      readWorkspace: () => online(workspaceWithBothAgents),
      runAgent: async (request, options) => {
        const text = String(request.messages!.at(-1)!.content);
        const key = options.idempotencyKey ?? request.runId;
        record('older protocol: send', key, { input: text });
        if (state.offline) return lost();
        const answer = answers.shift() ?? ordinary;
        const command = answer.admitted ? admit(request.threadId, key, text) : byKey(key);
        if (answer.heard === 'nothing') return never() as Promise<never>;
        if (answer.heard === 'connection lost')
          throw new TransportError('The connection was closed');
        if (answer.heard !== 'receipt') {
          const refused = await answer.heard;
          const { error } = (await refused.json()) as { error: { code: string } };
          throw new ApiError(refused.status, 'Refused by the fixture', error.code);
        }
        await options.onEvent({
          type: 'RUN_STARTED',
          threadId: request.threadId,
          runId: String(command!.number),
        } as AgentLiveEvent);
        return new Promise((_resolve, reject) =>
          options.signal?.addEventListener('abort', () => reject(options.signal!.reason), {
            once: true,
          }),
        );
      },
      readAgentUsage: async (agent) => ({ ...AGENT_USAGE, agentId: agent }),
      readAgentTranscript: async (agent) => {
        await state.conversation;
        requireReadable();
        return transcript(agent, history(agent), state.shared);
      },
      readAgentEvents: async () => ({ items: [] }),
      replayAgent: async (agent, { after = 0, follow = true, onEvent, signal }) => {
        if (!follow) {
          if (state.offline) return lost();
          // It ends at the recorded end, and here nothing was recorded that the page does not have.
          if (history(agent).items.length > after)
            throw new Error('This fixture does not record the older kind of events.');
          return;
        }
        return new Promise<void>((resolve) => {
          legacyListeners.add(onEvent);
          signal?.addEventListener(
            'abort',
            () => {
              legacyListeners.delete(onEvent);
              resolve();
            },
            { once: true },
          );
        });
      },
    });
  };

  /** The page of a shared Agent follows the older kind of live events. */
  const toSharedPage = (command: Admitted, role: 'user' | 'assistant', delta: string) => {
    const run = { threadId: command.agent, runId: String(command.turn) };
    const row = command.turn! + (role === 'user' ? 1 : 2);
    const messageId = `msg_${row}`;
    const events = [
      ...(role === 'user' ? [{ type: 'RUN_STARTED', ...run, cursor: command.turn! }] : []),
      { type: 'TEXT_MESSAGE_START', ...run, cursor: row, messageId, role },
      { type: 'TEXT_MESSAGE_CONTENT', ...run, messageId, delta },
      { type: 'TEXT_MESSAGE_END', ...run, messageId },
      ...(role === 'user' ? [] : [{ type: 'RUN_FINISHED', ...run, cursor: row + 1 }]),
    ] as AgentLiveEvent[];
    for (const event of events) for (const listener of [...legacyListeners]) listener(event);
  };

  return {
    fetch,
    cutOff: () => visit.abort(new TypeError('Failed to fetch')),
    state,
    requests,
    admitted,
    answers,
    connect,
    history,
    /** A message sent from another tab or device. */
    admitElsewhere: (text: string, agent = 'agt_1') =>
      admit(agent, `elsewhere-${admitted.length}`, text),
    /** The Agent starts to answer a message. */
    start(command: Admitted) {
      const events = history(command.agent);
      // A turn is numbered by its own row in the log.
      const turn = events.items.length + 1;
      become(command, 'running');
      command.turn = turn;
      events.add(
        { type: 'turn_started', turn_sequence: turn },
        {
          response_id: id('resp', command),
          command_id: id('cmd', command),
          turn_sequence: turn,
        },
      );
      events.add(
        { type: 'message', role: 'user', content: command.text },
        null,
        id('cmd', command),
      );
      if (state.shared) toSharedPage(command, 'user', command.text);
    },
    finish(command: Admitted, type: 'turn_completed' | 'turn_cancelled' = 'turn_completed') {
      become(command, 'completed');
      const events = history(command.agent);
      if (type === 'turn_completed')
        events.add({ type: 'message', role: 'assistant', content: answerTo(command) });
      events.add({ type, turn_sequence: command.turn });
      if (state.shared) toSharedPage(command, 'assistant', answerTo(command));
    },
    expire: (command: Admitted) => become(command, 'expired'),
    /** Another tab takes it out of the queue. */
    removeElsewhere: (command: Admitted) => become(command, 'cancelled'),
    /** Another tab changes the text of a message that waits. */
    editElsewhere(command: Admitted, text: string) {
      command.text = text;
      become(command, 'queued');
    },
    /** The answer to its request, for a test that lets it arrive later. */
    receiptOf,
    /** Before its turn is in the conversation, or during its turn. Nothing says so there. */
    park(command: Admitted) {
      become(command, 'parked');
      // The turn gets its number when the message is handed over.
      command.turn ??= history(command.agent).items.length + 1;
    },
    /**
     * The runtime went away after the message was handed to it. The conversation says only that
     * the turn was interrupted. Nobody knows how far the Agent came with it.
     */
    lose(command: Admitted) {
      become(command, 'lost');
      history(command.agent).add({ type: 'turn_cancelled', turn_sequence: command.turn });
    },
    /**
     * The same person signs in anew, here or in any other browser. The service then looks for
     * a key among the messages of the new sign-in only, and what still waited never starts.
     */
    signInAgain() {
      state.signIn += 1;
      for (const command of admitted) if (command.state === 'queued') become(command, 'revoked');
    },
    /** What reached the Agent, in order. */
    received: () => admitted.map(({ text, state: current }) => `${text} (${current})`),
  };
}

export type InputService = ReturnType<typeof inputService>;
