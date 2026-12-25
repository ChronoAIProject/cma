import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { CmaClientProvider } from '../../api/context';
import { mockConnectedAccount } from '../../test/connectedAccounts';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { useAgentDraft } from '../draft';
import { readAgentDraft } from '../draftStorage';
import { SharedAgent } from '../../resources/SharedAgent';
import { tabStorage } from '../../state/persisted';
import type { RecoveryPolicy } from '../transport/requestRecovery';
import {
  inputService,
  STARTED_AT,
  VIEWER,
  type InputService,
  type Sent,
} from './inputService.fixture';

const SHARED_AGENT = {
  access: 'shared',
  id: 'agt_1',
  title: 'Shared investigation',
  status: 'ready',
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-01T00:00:00Z',
} as const;

/** What a person sees of their messages, read from the rendered page only. */
export interface InputScreen {
  /** The text in the message box. */
  readonly box: string;
  /** Whether the text can be changed. */
  readonly editable: boolean;
  /** The composer's submit button, or the Stop button in its place. */
  readonly send: string;
  /** Every message in the conversation, with its delivery line. */
  readonly messages: readonly string[];
  /** Waiting messages above the composer. */
  readonly queue: readonly string[];
  /** Every other button that belongs to a message. */
  readonly actions: readonly string[];
  /** Every status line and alert, `(quiet)` when only a screen reader gets it. */
  readonly status: readonly string[];
  /** The draft that a reload brings back. */
  readonly saved: string;
  /** What a waiting message, its editor or a saved edit says besides all this. */
  readonly notes: readonly string[];
}

function name(button: HTMLElement) {
  const label = button.getAttribute('aria-label') ?? button.textContent;
  const disabled =
    (button as HTMLButtonElement).disabled || button.getAttribute('aria-disabled') === 'true';
  return disabled ? `${label} (disabled)` : label;
}

const stopButton = () => screen.queryByRole('button', { name: /^Stop(ping)? response/ });
const inside = (element: Element, selector: string) => element.closest(selector) !== null;
/** Rows that are leaving stay for a short animation, without meaning anything any more. */
const present = (element: Element) => !inside(element, '[data-presence="exiting"]');
const messageActions =
  /^(Recover pending request|Try again|Copy message|Copy edit|Dismiss|Retry|Refresh|Edit|Save|Cancel|Restore|Remove|Use|Connect)/;
/** Lines about the Agent's own work, the Sandbox observation and unrelated panels. */
const unrelated = /^(Checking Sandbox status|Working$|Thinking|Stopping)/;

export function inputScreen(agent = 'agt_1'): InputScreen {
  const box = screen.queryByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
  const submit =
    document.querySelector<HTMLElement>('.agent-composer button[type="submit"]') ?? stopButton();
  const queue = document.querySelector('.queued-messages');
  return {
    box: box?.value ?? 'absent',
    editable: box !== null && !box.disabled && !box.readOnly,
    send: submit ? name(submit) : 'absent',
    messages: [
      ...[...document.querySelectorAll<HTMLElement>('article.message--user')]
        .filter(present)
        .map((row) => {
          const delivery = row.querySelector('.message__delivery')?.textContent;
          const text = row.querySelector('.message__body > :not(.message__role)')!.textContent;
          return delivery ? `${text}: ${delivery}` : text;
        }),
      // A line of `InputMessages`: its text, what became of it, and why.
      ...[...document.querySelectorAll('[data-message-key^="local:"]:not(.message--user)')].map(
        (line) => [...line.querySelectorAll('p')].map((part) => part.textContent).join(': '),
      ),
    ],
    queue: [...document.querySelectorAll<HTMLElement>('.queued-message__content')]
      .filter(present)
      .map((row) => row.textContent),
    actions: screen
      .queryAllByRole('button')
      .filter((button) => present(button) && messageActions.test(name(button)))
      .filter((button) => name(button) !== 'Refresh access')
      .map(name),
    status: [...document.querySelectorAll<HTMLElement>('[role="status"], [role="alert"]')]
      .filter((row) => present(row) && !inside(row, 'header, article.message--user'))
      .filter((row) => row !== queue && row.textContent && !unrelated.test(row.textContent))
      .map((row) => `${row.textContent}${inside(row, '.sr-only') ? ' (quiet)' : ''}`),
    saved: savedDraft(agent),
    notes: sentences(),
  };
}

/** Every sentence of a row, an editor or a saved edit that no other field has. */
function sentences(): string[] {
  const places = '.queued-message, [aria-label="Unapplied queued edits"]';
  const elsewhere =
    'button, [role="button"], [role="status"], [role="alert"], .queued-message__content, .user-message';
  return [...document.querySelectorAll<HTMLElement>(places)]
    .filter(present)
    .flatMap((place) => [...place.querySelectorAll<HTMLElement>('*')])
    .filter((element) => present(element) && !inside(element, '[hidden]'))
    .filter((element) => !inside(element, elsewhere))
    .flatMap((element) => {
      if (element instanceof HTMLTextAreaElement) return [`[${element.value}]`];
      const text = [...element.childNodes]
        .filter((node) => node.nodeType === Node.TEXT_NODE)
        .map((node) => node.textContent)
        .join('')
        .trim();
      return text === '' || text === 'Queued ·'
        ? []
        : [`${text}${inside(element, '.sr-only') ? ' (quiet)' : ''}`];
    });
}

function savedDraft(agent: string) {
  try {
    return readAgentDraft(VIEWER, agent).content;
  } catch {
    return 'unreadable';
  }
}

/** Only what a message sends or asks. Reads that every open conversation makes are left out. */
function inWords({ request, key, body }: Sent): string[] {
  const path = request.replace(/\/api\/v2\/agents\/agt_\w+\//, '');
  const target = /responses\/resp_(\w+)\//.exec(path)?.[1];
  switch (path.replace(/resp_\w+/, '{response}')) {
    case 'POST responses': {
      const after = body!.after_turn_sequence;
      const answer = body!.answer_context;
      return [
        `send "${String(body!.input)}", ${key}${after === undefined ? '' : `, after turn ${String(after)}`}${answer ? ', as an answer' : ''}`,
      ];
    }
    case 'POST responses/receipt':
    case 'POST /api/v1/agui/run/receipt':
      return [`look up ${key}`];
    case 'POST responses/{response}/interrupt':
      return [`stop response ${target} and send "${String(body!.text)}", ${key}`];
    case 'POST responses/{response}/controls': {
      const { type, text } = body!.command as { type: string; text?: string };
      if (type === 'cancel') return [`stop response ${target}, ${key}`];
      return [`steer response ${target} with "${String(text)}", ${key}`];
    }
    case 'POST responses/{response}/controls/lookup':
      return [`look up ${key}`];
    case 'POST responses/{response}/queued-input':
      return [`change message ${target} to "${String(body!.text)}", ${key}`];
    case 'POST responses/{response}/queued-cancellation':
      return [`remove message ${target}, ${key}`];
    case 'POST /api/v1/agents/agt_1/input':
      return [`send (shared page) "${String(body!.text)}", ${key}`];
    case 'older protocol: send':
      return [`send (older protocol) "${String(body!.input)}", ${key}`];
    default:
      return [];
  }
}

/**
 * `rechecking` is the short check when a person returns to an open tab. `withdrawn` is the page
 * that replaces the conversation when the account may no longer read the Agent.
 */
export type Access = 'granted' | 'checking' | 'rechecking' | 'withdrawn';

export interface StageOptions {
  readonly protocol?: 'v2' | 'v1';
  /** The page that opens for an Agent somebody shared. */
  readonly shared?: true;
  readonly recovery?: RecoveryPolicy;
  /** A reload that cuts off requests ends the page before it draws what it makes of that. */
  readonly endsAtOnce?: true;
  /** What the service already knows when the page opens. */
  readonly before?: (service: InputService) => void;
}

/** One open conversation, driven through the service's answers and the page's own controls. */
export async function openStage(options: StageOptions = {}) {
  vi.useFakeTimers({ now: STARTED_AT });
  mockConnectedAccount(VIEWER);
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  // Polls and retries add jitter. Without it two runs send at the same times.
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const service = inputService(options.protocol);
  service.state.shared = options.shared === true;
  options.before?.(service);

  function View({
    client,
    agent,
    access,
  }: {
    readonly client: CmaWebClient;
    readonly agent: string;
    readonly access: Access;
  }) {
    const checking = access === 'checking' || access === 'rechecking';
    const withdrawn = access === 'withdrawn';
    const draft = useAgentDraft(client, VIEWER, agent);
    const controller = useAgentController(client, withdrawn ? undefined : agent, {
      viewerId: VIEWER,
      suspended: checking,
    });
    return (
      <CmaClientProvider client={client}>
        {withdrawn ? (
          <p>This Agent is not available.</p>
        ) : (
          <AgentSurface
            key={agent}
            agentId={agent}
            viewerId={VIEWER}
            accessAuthorized={!checking}
            accessUncertain={checking}
            recheckingDeliveries={access === 'rechecking'}
            lifecycleClient={client}
            draft={draft}
            controller={controller}
            onNavigate={() => {}}
          />
        )}
      </CmaClientProvider>
    );
  }

  const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
  let client = service.connect(options.recovery);
  let agent = 'agt_1';
  let access: Access = 'granted';
  const page = () =>
    options.shared ? (
      <CmaClientProvider client={client}>
        <SharedAgent
          viewerId={VIEWER}
          client={client.resourceViews!}
          web={client}
          detail={SHARED_AGENT}
          onAccessChanged={() => {}}
        />
      </CmaClientProvider>
    ) : (
      <View client={client} agent={agent} access={access} />
    );
  let view = render(page());
  await settle();
  const update = async () => {
    view.rerender(page());
    await settle();
  };
  const press = async (button: HTMLElement) => {
    await act(async () => fireEvent.click(button));
    await settle();
  };

  return {
    service,
    settle,
    screen: () => inputScreen(agent),
    /** What the page sent about messages since `from`, in plain words. */
    sent: (from = 0) => service.requests.slice(from).flatMap(inWords),
    async wait(ms: number) {
      for (let left = ms; left > 0; left -= 15_000) {
        await settle(Math.min(left, 15_000));
        for (const id of ['agt_1', 'agt_2']) service.history(id).heartbeat();
      }
      await settle();
    },
    async type(text: string) {
      fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
        target: { value: text },
      });
      await settle();
    },
    /** The composer's submit button, whatever its label says at this moment. */
    submit: () =>
      press(document.querySelector<HTMLElement>('.agent-composer button[type="submit"]')!),
    async send(text: string) {
      await this.type(text);
      await this.submit();
    },
    /** `position` if more than one button has this label. The first one is 1. */
    press: (label: string | RegExp, position?: number) =>
      press(
        position === undefined
          ? screen.getByRole('button', { name: label })
          : screen.getAllByRole('button', { name: label })[position - 1]!,
      ),
    stop: () => press(stopButton()!),
    async chooseInterrupt() {
      fireEvent.click(screen.getByRole('button', { name: 'Steering mode: Queue' }));
      fireEvent.click(screen.getByRole('menuitemradio', { name: /Interrupt/ }));
      await settle();
    },
    async editQueued(position: number, text: string) {
      const row = screen.getByRole('article', { name: `Queued message ${position}` });
      await press(within(row).getByRole('button', { name: 'Edit queued message content' }));
      fireEvent.change(within(row).getByRole('textbox'), { target: { value: text } });
      await press(within(row).getByRole('button', { name: /^Save/ }));
    },
    async start(position = service.admitted.length - 1) {
      await act(async () => service.start(service.admitted[position]!));
      await settle();
    },
    async finish(position: number, type?: 'turn_completed' | 'turn_cancelled') {
      await act(async () => service.finish(service.admitted[position]!, type));
      // The activity row leaves with a short animation.
      await settle(1000);
    },
    async setAccess(value: Access) {
      access = value;
      await update();
    },
    async open(value: string) {
      agent = value;
      await update();
    },
    async setOffline(offline: boolean) {
      service.state.offline = offline;
      await act(async () => window.dispatchEvent(new Event(offline ? 'offline' : 'online')));
      await settle();
    },
    /**
     * A page load: storage stays, everything in memory is new. A browser can let the requests under
     * way fail first, while the page before still runs and saves what it makes of that.
     */
    async reload(cutsOff = false) {
      let kept: readonly (readonly [string, string])[] | undefined;
      if (cutsOff && options.endsAtOnce)
        await act(async () => {
          service.cutOff();
          for (let turn = 0; turn < 200; turn += 1) await Promise.resolve();
          kept = Object.entries<string>(tabStorage());
        });
      else if (cutsOff) {
        service.cutOff();
        await settle();
      }
      view.unmount();
      await settle();
      if (kept) {
        tabStorage().clear();
        for (const [key, value] of kept) tabStorage().setItem(key, value);
      }
      client = service.connect(options.recovery);
      view = render(page());
      await settle();
    },
    close() {
      // Queries hear of the network only while a page is open, and remember it for the next one.
      if (service.state.offline) act(() => void window.dispatchEvent(new Event('online')));
      view.unmount();
    },
  };
}

export type Stage = Awaited<ReturnType<typeof openStage>>;
