import { createClient } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { createRestWebClient } from '../../api/rest';
import { currentTransportUser } from '../../auth/retryMetadata';
import type { AuthProvider, AuthState } from '../../auth/types';
import { tabStorage } from '../../state/persisted';
import {
  WIRE_AGENT,
  WIRE_SANDBOX_DETAIL,
  WIRE_WORKSPACE_DETAIL,
  WIRE_WORKTREE,
} from '../../test/rest';
import { taskExperience } from '../../test/taskExperience';
import { json } from '../transport/controller.fixture';
import {
  commandStatus,
  controlReceipt,
  observation,
  queuedStatus,
} from '../transport/controls.fixture';
import { transcript } from './inputService.fixture';

export const VIEWER = 'alice';
export const STARTED_AT = Date.parse('2026-09-16T00:00:00Z');
/** Every answer takes this long, so the times of the requests show what waits for what. */
export const LATENCY = 10;

export type Agent = 'agt_1' | 'agt_2' | 'agt_3';

/** Everything the page asks about a conversation. Other requests are answered but not listed. */
export type Read =
  | 'account'
  | 'access'
  | 'permissions'
  | 'protocol'
  | 'agent'
  | 'workspace'
  | 'transcript'
  | 'usage'
  | 'events'
  | 'head'
  | 'stream'
  | 'queue'
  | 'reviews'
  | 'send'
  | 'receipt'
  | 'controls'
  | 'stop'
  | 'lookup'
  | 'command'
  | 'old events'
  | 'old stream'
  | 'old send'
  | 'old stop'
  | 'restart'
  | 'sandbox events';

type Answer = Response | 'lost';
type Planned = Answer | Promise<Answer> | (() => Answer | Promise<Answer>);

interface Entry {
  readonly at: number;
  readonly text: string;
}

interface OpenStream {
  readonly agent: Agent;
  readonly old: boolean;
  readonly send: (frame: string) => void;
  readonly close: () => void;
}

export function refuse(status: number, code: string, retryAfter?: number) {
  const response = json(
    {
      type: 'about:blank',
      title: 'Refused',
      status,
      code,
      detail: 'Refused by the fixture',
      error: { type: 'server_error', code, message: 'Refused by the fixture', param: null },
    },
    status,
  );
  if (retryAfter !== undefined) response.headers.set('Retry-After', String(retryAfter));
  return response;
}

const sse = (event: string, data: unknown, id?: string | number) =>
  `${id === undefined ? '' : `id: ${id}\n`}event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;

interface Item {
  readonly sequence: number;
  readonly appended_at: string;
  readonly kind: { readonly type: string; readonly [field: string]: unknown };
  readonly response_binding: unknown;
}

/** A message that waits. The number is its place in the order of admission. */
function waitingStatus(number: number) {
  const status = queuedStatus(commandStatus(`resp_${number}`));
  const ids = { command_id: `cmd_${number}`, agent_order: number };
  return { ...status, receipt: { ...status.receipt, ...ids } };
}

/** The command that started a turn, in the only form that the server's transcript passes on. */
const commandOf = (turn: number) => `cmd_${turn.toString(16).padStart(32, '0')}`;

/** The client has names of its own for the fields. This gives the names of the server back. */
function wireNames(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(wireNames);
  if (typeof value !== 'object' || value === null) return value;
  return Object.fromEntries(
    Object.entries(value).map(([name, field]) => [
      name.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`),
      wireNames(field),
    ]),
  );
}

/** The recorded events of one Agent. Every other projection is computed from them. */
class Log {
  readonly items: Item[] = [];
  incarnation = 'a'.repeat(64);

  constructor(private readonly agent: Agent) {}

  cursor = (sequence: number) => `ag1.${this.incarnation}.${sequence}`;

  add(kind: Item['kind'], binding: unknown = null): Item {
    const item = {
      sequence: this.items.length + 1,
      appended_at: new Date().toISOString(),
      kind,
      response_binding: binding,
    };
    this.items.push(item);
    return item;
  }

  private wire = (item: Item) => ({ cursor: this.cursor(item.sequence), ...item });

  page(limit: number, after = 0, through = this.items.length) {
    const items = this.items.slice(after, Math.min(after + limit, through)).map(this.wire);
    const last = after + items.length;
    return {
      object: 'cma.agent.event_page',
      schema_version: 1,
      agent_id: this.agent,
      incarnation: this.incarnation,
      through_cursor: this.cursor(through),
      items,
      next_page_cursor: last < through ? `ags1.${this.incarnation}.${through}.${last}` : null,
    };
  }

  get activeTurn(): Item | undefined {
    const last = this.items
      .filter(({ kind }) =>
        ['turn_started', 'turn_completed', 'turn_failed', 'turn_cancelled'].includes(kind.type),
      )
      .at(-1);
    return last?.kind.type === 'turn_started' ? last : undefined;
  }

  head() {
    const active = this.activeTurn;
    return {
      object: 'cma.agent.event_head',
      schema_version: 1,
      agent_id: this.agent,
      incarnation: this.incarnation,
      through_cursor: this.cursor(this.items.length),
      active_turn: active ? this.wire(active) : null,
    };
  }

  frame = (item: Item) =>
    sse(
      'cma.agent.event',
      { ...this.wire(item), agent_id: this.agent, incarnation: this.incarnation },
      this.cursor(item.sequence),
    );

  /** The server sends this as soon as a new stream has caught up, also when nothing is running. */
  caughtUp = () =>
    sse('cma.agent.live_gap', {
      agent_id: this.agent,
      incarnation: this.incarnation,
      turn_sequence: this.activeTurn?.sequence ?? null,
      frames: null,
      reason: 'reconnected',
    });

  transcript() {
    const items = this.items.map((item, index) =>
      this.items[index - 1]?.kind.type === 'turn_started'
        ? { ...item, message_command_id: commandOf(index) }
        : item,
    );
    return wireNames(transcript(this.agent, { items }, false));
  }

  usage = () => ({
    agent_id: this.agent,
    through_seq: this.items.length,
    input_tokens: 10,
    output_tokens: 5,
    context_used: 15,
    context_window: 100,
  });

  oldPage(limit: number, after: number) {
    const items = this.items.slice(after, after + limit);
    const last = after + items.length;
    return {
      items: items.map(({ sequence, appended_at, kind }) => ({
        seq: sequence,
        appended_at,
        kind: oldKind(kind),
      })),
      ...(last < this.items.length ? { next: last } : {}),
    };
  }

  oldFrame({ sequence, kind, appended_at: timestamp }: Item) {
    const turn = this.items
      .slice(0, sequence)
      .filter((item) => item.kind.type === 'turn_started')
      .at(-1)!;
    const run = { threadId: this.agent, runId: String(turn.sequence), timestamp };
    const frame = (type: string, fields: object, id?: number) =>
      sse(type, { type, ...run, ...fields }, id);
    switch (kind.type) {
      case 'turn_started':
        return frame('RUN_STARTED', {}, sequence);
      case 'message': {
        const messageId = `msg_${sequence}`;
        return (
          frame('TEXT_MESSAGE_START', { messageId, role: kind.role }) +
          frame('TEXT_MESSAGE_CONTENT', { messageId, delta: kind.content }) +
          frame('TEXT_MESSAGE_END', { messageId }, sequence)
        );
      }
      case 'turn_completed':
        return frame('RUN_FINISHED', { outcome: { type: 'complete' } }, sequence);
      case 'turn_failed': {
        const failure = kind.failure as { class: string; detail: string };
        return frame('RUN_ERROR', { code: failure.class, message: failure.detail }, sequence);
      }
      case 'turn_cancelled':
        return frame('RUN_FINISHED', { outcome: { type: 'interrupt', interrupts: [] } }, sequence);
      default:
        throw new Error(`The older stream of this fixture cannot carry ${kind.type}.`);
    }
  }
}

function oldKind(kind: Item['kind']) {
  switch (kind.type) {
    case 'message':
      return {
        type: kind.role === 'user' ? 'owner_message' : 'agent_message',
        content: kind.content,
      };
    case 'tool_started':
      return { ...kind, type: 'tool_call_started' };
    case 'tool_updated':
      return { ...kind, type: 'tool_call_updated' };
    case 'turn_cancelled':
      return { ...kind, type: 'turn_interrupted' };
    default:
      return kind;
  }
}

/** The part of the service that an open conversation reads from, at the level of the network. */
export function readService(protocol: 'v2' | 'v1' = 'v2') {
  const logs = new Map<Agent, Log>();
  const log = (agent: Agent) => {
    const known = logs.get(agent) ?? new Log(agent);
    logs.set(agent, known);
    return known;
  };
  const entries: Entry[] = [];
  /** Every request, also those that are not listed above. */
  const asked: Entry[] = [];
  const plans = new Map<Read, Planned[]>();
  const streams = new Set<OpenStream>();
  const state = {
    pageSize: 200,
    identity: {
      status: 'authenticated',
      user: { id: VIEWER, handle: 'Alice', visitor: false, capabilities: ['use_own_sandboxes'] },
    } as AuthState,
    /** Changes of an Agent's detail, by id. */
    details: {} as Partial<Record<Agent, object>>,
    /** Whether the server sends the signs of life of an idle stream. */
    heartbeats: true,
    sandbox: {
      lifecycle: { pause: { allowed: true }, revive: { allowed: false, reason: 'not_paused' } },
    } as object,
    sandboxEvents: 0,
    /** The messages that wait for the first Agent, by number, and those that need a look. */
    waiting: [] as { readonly number: number; readonly text: string }[],
    reviews: [] as number[],
    /** Requests that this service does not know. */
    unlisted: new Set<string>(),
  };

  let stopStatus: (() => object) | undefined;

  const note = (text: string) => void entries.push({ at: Date.now(), text });

  /** One request with its delay, and with a note if the page gives it up. */
  const answer = (
    read: Read,
    text: string,
    signal: AbortSignal | null | undefined,
    ordinary: () => Answer,
  ) => {
    note(text);
    const planned = plans.get(read)?.shift() ?? ordinary;
    return new Promise<Response>((resolve, reject) => {
      let waiting = true;
      signal?.addEventListener(
        'abort',
        () => {
          if (!waiting) return;
          waiting = false;
          note(`cancelled: ${text}`);
          reject(signal.reason);
        },
        { once: true },
      );
      void Promise.resolve(typeof planned === 'function' ? planned() : planned).then((value) =>
        setTimeout(() => {
          if (!waiting) return;
          waiting = false;
          if (value === 'lost') reject(new TypeError('connection closed'));
          else resolve(value);
        }, LATENCY),
      );
    });
  };

  const openStream = (
    agent: Agent,
    after: number,
    text: string,
    signal: AbortSignal | null | undefined,
    old: boolean,
    follow: boolean,
  ) => {
    let own: OpenStream;
    signal?.addEventListener(
      'abort',
      () => {
        if (streams.delete(own)) note(`cancelled: ${text}`);
      },
      { once: true },
    );
    // An idle stream receives a sign of life every 15 seconds.
    const pulse = setInterval(() => {
      if (!streams.has(own)) clearInterval(pulse);
      else if (state.heartbeats) own.send(':\n\n');
    }, 15_000);
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        const send = (frame: string) => controller.enqueue(new TextEncoder().encode(frame));
        own = { agent, old, send, close: () => controller.close() };
        streams.add(own);
        const events = log(agent);
        for (const item of events.items.slice(after))
          send(old ? events.oldFrame(item) : events.frame(item));
        if (!follow) {
          // The server closes at the recorded end and sends no unrecorded text.
          streams.delete(own);
          controller.close();
        } else if (!old) send(events.caughtUp());
      },
    });
    return new Response(body, { headers: { 'content-type': 'text/event-stream' } });
  };

  const wireAgent = (id: Agent) => ({
    ...WIRE_AGENT,
    id,
    title: `Agent ${id.at(-1)}`,
    worktree: { ...WIRE_AGENT.worktree, id: `wkt_${id.at(-1)}` },
    workspace: { ...WIRE_AGENT.workspace, id: 'wsp_1' },
    sandbox: { ...WIRE_AGENT.sandbox, id: 'sbx_1' },
    ...state.details[id],
  });
  const wireWorkspace = () => ({
    ...WIRE_WORKSPACE_DETAIL,
    id: 'wsp_1',
    sandbox_id: 'sbx_1',
    worktrees: [
      {
        ...WIRE_WORKTREE,
        id: 'wkt_1',
        workspace_id: 'wsp_1',
        sandbox_id: 'sbx_1',
        agent_id: 'agt_1',
      },
    ],
    agents: [],
  });

  const route = (url: URL, init: RequestInit | undefined): Promise<Response> | Response => {
    const { pathname: path, searchParams } = url;
    const signal = init?.signal;
    const post = init?.method === 'POST';
    asked.push({ at: Date.now(), text: `${init?.method ?? 'GET'} ${path}` });
    const body = typeof init?.body === 'string' ? JSON.parse(init.body) : undefined;
    const known = /^\/api\/(?:v1|v2|agent-manager\/v1)\/agents\/(agt_[123])(?:\/(.+))?$/.exec(path);
    const agent = (known?.[1] ?? body?.threadId ?? searchParams.get('thread_id')) as Agent;
    const other = agent === 'agt_2' || agent === 'agt_3' ? ` (${agent})` : '';
    const follow = searchParams.get('follow') !== 'false';
    const ask = (read: Read, ordinary: () => Answer, text: string = read) =>
      answer(read, `${text}${other}`, signal, ordinary);

    if (path === '/api/v2/ui/transport')
      return ask('protocol', () =>
        protocol === 'v1'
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
            }),
      );
    if (path.startsWith('/api/v1/resource-access/'))
      return ask('permissions', () =>
        json({
          owner: { kind: 'person', is_current_person: true },
          capabilities: ['view_details', 'view_history', 'view_files', 'interact', 'operate_agent'],
          revalidate_at: null,
          policy_revision: 1,
        }),
      );
    const message = /^\/api\/v2\/commands\/cmd_(\d)$/.exec(path)?.[1];
    if (message) return ask('command', () => json(waitingStatus(Number(message))));
    // The only other command that these rows ask about is a Stop. It is done when its turn has ended.
    if (path.startsWith('/api/v2/commands/'))
      return ask('command', () => json(stopStatus ? stopStatus() : queuedStatus()));
    if (path === '/api/v1/agui/events') {
      const after = Number(searchParams.get('starting_after'));
      const text = `old stream after ${after}`;
      return ask(
        'old stream',
        () => openStream(agent, after, `${text}${other}`, signal, true, follow),
        text,
      );
    }
    if (path === '/api/v1/agui/run') return ask('old send', () => oldRun(agent, body));
    if (path === '/api/v1/sandboxes/sbx_1/events') {
      const after = Number(searchParams.get('after') ?? 0);
      return ask('sandbox events', () =>
        json(
          Array.from({ length: Math.max(0, state.sandboxEvents - after) }, (_, index) => ({
            sandbox_id: 'sbx_1',
            seq: after + index + 1,
            appended_at: new Date().toISOString(),
            kind: { type: 'created' },
          })),
        ),
      );
    }
    if (path === '/api/v1/sandboxes/sbx_1')
      return json({ ...WIRE_SANDBOX_DETAIL, id: 'sbx_1', owner: VIEWER, ...state.sandbox });
    if (path === '/api/v1/workspaces/wsp_1') return ask('workspace', () => json(wireWorkspace()));

    const events = log(agent);
    const part = known?.[2];
    if (known && part === undefined) {
      const access = new Headers(init?.headers).get('X-Request-Id') === 'access';
      return ask(access ? 'access' : 'agent', () => json(wireAgent(agent)));
    }
    switch (part) {
      case 'transcript':
        return ask('transcript', () => json(events.transcript()));
      case 'usage':
        return ask('usage', () => json(events.usage()));
      case 'events': {
        if (path.startsWith('/api/v1/')) {
          const after = Number(searchParams.get('after') ?? 0);
          return ask(
            'old events',
            () => json(events.oldPage(state.pageSize, after)),
            `old events after ${after}`,
          );
        }
        const after = Number(searchParams.get('after_cursor')?.split('.').at(-1) ?? 0);
        const text = `stream after ${after}`;
        return ask(
          'stream',
          () => openStream(agent, after, `${text}${other}`, signal, false, follow),
          text,
        );
      }
      case 'events/snapshot': {
        const [through, after] = (searchParams.get('page_cursor') ?? '')
          .split('.')
          .slice(2)
          .map(Number);
        return ask(
          'events',
          () => json(events.page(state.pageSize, after, through)),
          after === undefined ? 'events' : `events after ${after}`,
        );
      }
      case 'events/head':
        return ask('head', () => json(events.head()));
      case 'queued-inputs':
        return ask('queue', () =>
          json({
            object: 'cma.agent.queued_inputs',
            agent_id: agent,
            data: state.waiting.map(({ number, text }) => ({
              response: waitingStatus(number),
              command_revision: 1,
              text,
              editable: true,
            })),
            next_after: null,
          }),
        );
      case 'responses':
        return ask('send', () => 'lost');
      case 'responses/receipt':
        return ask('receipt', () => json(null));
      case 'command-reviews':
        return ask('reviews', () =>
          json({
            object: 'cma.agent.command_reviews',
            agent_id: agent,
            data: state.reviews.map((number) => ({
              command_id: `cmd_${number}`,
              response_id: `resp_${number}`,
              status: 'in_progress',
              delivery: 'dispatch_fenced',
              review_required: true,
            })),
            next_after: null,
          }),
        );
      case 'interrupt':
        return ask('old stop', () => new Response(null, { status: 202 }));
      case 'restart':
        return ask('restart', () =>
          json(
            {
              agent_id: agent,
              worktree_id: 'wkt_1',
              operation_id: 'op_1',
              accepted_at: new Date().toISOString(),
            },
            202,
          ),
        );
      case 'message-feedback':
        return json({ items: [], next: null });
      case 'settings':
        return json({
          model: 'gpt-6',
          reasoning_effort: 'high',
          permission_mode: 'autonomous',
          pending: false,
        });
      case 'suggestions':
        return json({ status: 'empty', set: null });
      case 'source':
        return json({ agent_id: agent, origin: { type: 'manual' } });
      case 'provenance':
        return json({
          agent_id: agent,
          created_at: new Date(STARTED_AT).toISOString(),
          creation_origin: 'manual',
        });
      case 'channel-usage':
        return json({
          agent_id: agent,
          channel_usage: {
            active: false,
            has_history: false,
            first_used_at: null,
            last_used_at: null,
          },
        });
    }
    const control = /^responses\/([^/]+)\/controls(\/lookup)?$/.exec(part ?? '');
    if (control) {
      const [, response, lookup] = control;
      const turn = events.activeTurn?.sequence ?? 1;
      if (lookup) return ask('lookup', () => json({ state: 'unknown' }), 'look up the Stop');
      if (post)
        return ask('stop', () => {
          stopStatus = () =>
            events.activeTurn?.sequence === turn ? queuedStatus() : commandStatus(null, turn, true);
          return json(controlReceipt(response!, body), 202);
        });
      return ask('controls', () => json(observation(response, turn, 10, commandOf(turn))));
    }
    state.unlisted.add(`${init?.method ?? 'GET'} ${path}`);
    return refuse(404, 'not_found');
  };

  /** The older protocol answers a message with the events of its turn. */
  const oldRun = (agent: Agent, body: { messages: { content: string }[] }) => {
    const events = log(agent);
    const from = events.items.length;
    startTurn(agent, body.messages.at(-1)!.content, false);
    finishTurn(agent, `Answer to ${body.messages.at(-1)!.content}`, false);
    const frames = events.items.slice(from).map((item) => events.oldFrame(item));
    return new Response(frames.join(''), { headers: { 'content-type': 'text/event-stream' } });
  };

  const add = (agent: Agent, kind: Item['kind'], binding?: unknown, live = true) => {
    const events = log(agent);
    const item = events.add(kind, binding);
    if (live)
      for (const stream of streams)
        if (stream.agent === agent)
          stream.send(stream.old ? events.oldFrame(item) : events.frame(item));
    return item;
  };
  const startTurn = (agent: Agent, text: string, live = true) => {
    const turn = log(agent).items.length + 1;
    add(
      agent,
      { type: 'turn_started', turn_sequence: turn },
      { response_id: `resp_${turn}`, command_id: commandOf(turn), turn_sequence: turn },
      live,
    );
    add(agent, { type: 'message', role: 'user', content: text }, null, live);
  };
  const finishTurn = (agent: Agent, text: string, live = true) => {
    const turn = log(agent).activeTurn!.sequence;
    add(agent, { type: 'message', role: 'assistant', content: text }, null, live);
    add(agent, { type: 'turn_completed', turn_sequence: turn }, null, live);
  };

  const provider: AuthProvider = {
    current: async (signal) => {
      try {
        asked.push({ at: Date.now(), text: 'account' });
        const response = await answer('account', 'account', signal, () => json(state.identity));
        return (await response.json()) as AuthState;
      } catch {
        return {
          status: 'error',
          reason: 'identity_unavailable',
          message: 'Could not verify your identity.',
          retry: { kind: 'transport' },
        };
      }
    },
    signIn: async () => {},
    signOut: async () => {},
  };
  const next = (read: Read, ...answers: Planned[]) =>
    void plans.set(read, [...(plans.get(read) ?? []), ...answers]);

  return {
    state,
    log,
    entries,
    asked,
    note,
    provider,
    /** The next answers to one kind of request, in order, before the ordinary ones. */
    next,
    /** The next request of this kind waits until the returned function is called. */
    hold(read: Read) {
      let release!: (answer: Answer) => void;
      const held = new Promise<Answer>((resolve) => (release = resolve));
      next(read, held);
      return release;
    },
    /** A page load. Everything the previous page kept in memory is gone. */
    connect(): CmaWebClient {
      const sdk = createClient({
        baseUrl: 'https://cma.test',
        fetch: async (input, init) => route(new URL(String(input)), init),
      });
      // Both reads of the detail use one address. The page's access check gets a name here.
      const readAccessible = sdk.agents.readAccessible.bind(sdk.agents);
      sdk.agents.readAccessible = (id, options) =>
        readAccessible(id, { ...options, requestId: 'access' });
      return {
        ...createRestWebClient(sdk, {
          storage: tabStorage(),
          currentUser: currentTransportUser(provider),
        }),
        taskExperience: taskExperience(VIEWER),
      };
    },
    add,
    startTurn,
    finishTurn,
    turn(agent: Agent, question: string, reply: string, live = true) {
      startTurn(agent, question, live);
      finishTurn(agent, reply, live);
    },
    /** Text that is not recorded yet. */
    fragment(agent: Agent, delta: string, after = log(agent).items.length) {
      const events = log(agent);
      const turn = events.activeTurn!.sequence;
      const current = sse('cma.agent.live', {
        agent_id: agent,
        incarnation: events.incarnation,
        turn_sequence: turn,
        after_sequence: after,
        message_id: 'live_text',
        kind: 'text_delta',
        delta,
      });
      const older = sse('TEXT_MESSAGE_CONTENT', {
        type: 'TEXT_MESSAGE_CONTENT',
        threadId: agent,
        runId: String(turn),
        messageId: 'live_text',
        delta,
        'cma:live': true,
      });
      for (const stream of streams)
        if (stream.agent === agent) stream.send(stream.old ? older : current);
    },
    frame(text: string) {
      for (const stream of streams) stream.send(text);
    },
    get streaming() {
      return streams.size;
    },
    /** The server ends the open streams, as it does when a lease or a replica ends. */
    endStreams() {
      for (const stream of [...streams]) {
        streams.delete(stream);
        stream.close();
      }
    },
  };
}

export type ReadService = ReturnType<typeof readService>;
