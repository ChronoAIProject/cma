import { act, fireEvent, render, screen } from '@testing-library/react';
import { useEffect, useState, type ReactNode } from 'react';
import { vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { CmaClientProvider } from '../../api/context';
import { AuthContextProvider, useAuth } from '../../auth/context';
import { QueryIdentityProvider, ReadRuntimeProvider } from '../../data/QueryIdentityProvider';
import { bindAuthRuntime, createReadRuntime } from '../../data/readRuntime';
import { useConsoleAgentAccess } from '../../resources/consoleAgentAccess';
import { useConsoleScope } from '../../resources/useConsoleScope';
import type { AppRoute } from '../../routing/routes';
import { tabCleanup } from '../../tabCleanup';
import { mockConnectedAccount } from '../../test/connectedAccounts';
import type { SelectedRetiredAgent } from '../../useDeletionNoticeReconciliation';
import { accessRequests } from '../accessRequests';
import { AgentSurface } from '../AgentSurface';
import { useAgentController } from '../controller';
import { useNavigationOpeningPreparation } from '../useOpeningPreparation';
import {
  readService,
  STARTED_AT,
  VIEWER,
  type Agent,
  type ReadService,
} from './readService.fixture';

const restartButton = () =>
  [...document.querySelectorAll('button')].find(({ textContent }) => /^Restart/.test(textContent));
const stopButton = () =>
  [...document.querySelectorAll<HTMLButtonElement>('.agent-composer button')].find((button) =>
    /^Stop/.test(button.ariaLabel ?? button.textContent),
  );
/** Rows that are leaving stay for a short animation, without meaning anything any more. */
const present = (element: Element) => element.closest('[data-presence="exiting"]') === null;
/** Lines about the Sandbox observation, which this recording is not about. */
const unrelated = /^(Checking Sandbox status|Sandbox status)/;
/** Only some notices have a role. The others are announced by a region of the page. */
const noticeRows =
  '[role="status"], [role="alert"], [role="status"] + p, .agent-surface__history-notice, .agent-surface__alerts p';

function messageText(row: HTMLElement) {
  const text = [...row.querySelector('.message__body')!.children].find(
    (part) => !part.matches('.message__role, .message__delivery'),
  );
  return text?.textContent ?? '';
}

/**
 * What a person sees of the conversation, read from the rendered page only: title and status, the
 * messages and tools, every notice, `(quiet)` when only a screen reader gets it, Restart and Stop.
 */
function shown(): string[] {
  const header = document.querySelector('header');
  const title = header?.querySelector('h1')?.firstElementChild?.textContent;
  const status = header?.querySelector('.agent-toolbar__status')?.textContent;
  const rows = [
    ...document.querySelectorAll<HTMLElement>('article.message, .agent-event--tool'),
  ].filter(present);
  const notices = [...document.querySelectorAll<HTMLElement>(noticeRows)]
    .filter((row) => present(row) && !header?.contains(row))
    .filter((row) => !row.parentElement!.closest(noticeRows))
    .filter((row) => row.textContent && !unrelated.test(row.textContent))
    .map((row) => {
      // A countdown says something new every second.
      const text = row.textContent.replace(/in \d+s/, 'in some seconds');
      return `notice: ${text}${row.closest('.sr-only') ? ' (quiet)' : ''}`;
    });
  const possible = (button: HTMLButtonElement) => (button.disabled ? 'not possible' : 'possible');
  const restart = restartButton();
  const stop = stopButton();
  return [
    ...(title ? [`title: ${title}`] : []),
    ...(status ? [`status: ${status.split(/\d|Sandbox|Read only/)[0]!}`] : []),
    ...rows.map((row) => {
      if (!row.classList.contains('message')) return `tool: ${row.textContent}`;
      const who = row.classList.contains('message--user') ? 'person' : 'agent';
      return `${who}: ${messageText(row)}`;
    }),
    ...notices,
    ...(restart ? [`restart: ${possible(restart)}`] : []),
    ...(stop ? [`stop: ${possible(stop)}`] : []),
  ];
}

interface PageProps {
  readonly client: CmaWebClient;
  readonly agent: Agent | undefined;
  readonly retired: SelectedRetiredAgent | undefined;
  readonly service: ReadService;
  readonly intentRef: { current?: (agent: string, active: boolean) => void };
}

/** The page's own number for an account and its rights, as the application counts it. */
function Account({ children }: { readonly children: (user: string, epoch: number) => ReactNode }) {
  const { state: identity } = useAuth();
  const key =
    identity.status === 'authenticated'
      ? JSON.stringify([identity.user.id, identity.user.visitor, identity.user.capabilities])
      : identity.status === 'anonymous'
        ? 'anonymous'
        : undefined;
  const [scope, setScope] = useState({ key, epoch: 0 });
  if (key !== undefined && scope.key !== key) setScope({ key, epoch: scope.epoch + 1 });
  return (
    <QueryIdentityProvider epoch={scope.epoch}>
      {identity.status === 'authenticated' ? (
        children(identity.user.id, scope.epoch)
      ) : (
        <p role="status">{identity.status}</p>
      )}
    </QueryIdentityProvider>
  );
}

/** The open conversation with its checks of access, without the parts of the page around it. */
function Conversation({
  client,
  agent,
  retired,
  service,
  intentRef,
  user,
  epoch,
}: PageProps & { readonly user: string; readonly epoch: number }) {
  const route: AppRoute =
    agent === undefined ? { kind: 'agent_manager' } : { kind: 'agent', agentId: agent };
  const scope = useConsoleScope(client.resourceViews, user, route);
  const access = useConsoleAgentAccess(
    client,
    agent,
    user,
    epoch,
    () => {},
    true,
    scope.agentAuthority,
  );
  const { accessUncertain, personalAgentId, agentAccess } = access;
  const onIntent = useNavigationOpeningPreparation(client, user);
  useEffect(() => {
    intentRef.current = onIntent;
  }, [intentRef, onIntent]);
  const selectedRetired = retired && { ...retired, viewerId: user, authEpoch: epoch };
  const controller = useAgentController(client, personalAgentId, {
    viewerId: user,
    authEpoch: epoch,
    selectedRetired,
    suspended: accessUncertain,
    authorizedLineage: agentAccess.personalLineage,
    onHierarchyChange: () => service.note('refresh the sidebar'),
  });
  if (agent === undefined) return <p>Home</p>;
  if (personalAgentId === undefined)
    return <p role="status">Agent access: {agentAccess.state.status}</p>;
  return (
    <>
      <button onClick={controller.reload}>Load again</button>
      <button onClick={controller.refreshDetail}>Refresh the details</button>
      <AgentSurface
        key={agent}
        agentId={agent}
        viewerId={user}
        selectedRetired={selectedRetired}
        accessAuthorized={agentAccess.personalReady && !accessUncertain}
        accessUncertain={accessUncertain}
        recheckingDeliveries={access.recheckingPersonalView}
        firstSendContext={{ authEpoch: epoch, visible: true }}
        lifecycleClient={client}
        controller={controller}
        onNavigate={() => {}}
      />
    </>
  );
}

export interface StageOptions {
  readonly protocol?: 'v2' | 'v1';
  readonly agent?: Agent;
  /** What the service already knows when the page opens. */
  readonly before?: (service: ReadService) => void;
}

/** One page, driven through the service's answers, the browser's tab and the page's own buttons. */
export async function openStage(options: StageOptions = {}) {
  vi.useFakeTimers({ now: STARTED_AT });
  mockConnectedAccount(VIEWER);
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
  // Polls and retries add jitter. Without it two runs send at the same times.
  vi.spyOn(Math, 'random').mockReturnValue(0);
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const service = readService(options.protocol);
  options.before?.(service);

  let client: CmaWebClient;
  let agent = options.agent ?? 'agt_1';
  let home = false;
  let retired: SelectedRetiredAgent | undefined;
  const intentRef: PageProps['intentRef'] = {};
  let runtime: ReturnType<typeof createReadRuntime>;
  let provider: typeof service.provider;
  const load = () => {
    client = service.connect();
    runtime = createReadRuntime();
    provider = { ...service.provider };
    bindAuthRuntime(provider, runtime);
  };
  const page = () => (
    <ReadRuntimeProvider runtime={runtime}>
      <AuthContextProvider provider={provider} tabCleanup={tabCleanup}>
        <Account>
          {(user, epoch) => (
            <CmaClientProvider client={client}>
              <Conversation
                client={client}
                agent={home ? undefined : agent}
                retired={retired}
                service={service}
                intentRef={intentRef}
                user={user}
                epoch={epoch}
              />
            </CmaClientProvider>
          )}
        </Account>
      </AuthContextProvider>
    </ReadRuntimeProvider>
  );

  const settle = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
  load();
  let view = render(page());
  let since = STARTED_AT;
  let read = 0;
  let screenBefore: string[] = [];
  /** One line for the requests of one moment, and one for what became visible or went away. */
  const story = (lines: string[]) => {
    const at = (time: number) => `${time - since} ms: `;
    const requests = service.entries.slice(read);
    read = service.entries.length;
    for (let index = 0; index < requests.length;) {
      const { at: time } = requests[index]!;
      const same = requests.slice(index).findIndex((entry) => entry.at !== time);
      const group = requests.slice(index, same < 0 ? undefined : index + same);
      lines.push(at(time) + group.map(({ text }) => text).join(' + '));
      index += group.length;
    }
    const now = shown();
    const gone = screenBefore.filter((line) => !now.includes(line));
    const fresh = now.filter((line) => !screenBefore.includes(line));
    if (gone.length) lines.push(`${at(Date.now())}  no longer | ${gone.join(' | ')}`);
    if (fresh.length) lines.push(`${at(Date.now())}  shows | ${fresh.join(' | ')}`);
    screenBefore = now;
  };
  const update = async () => {
    view.rerender(page());
    await settle();
  };
  const showTab = async (visible: boolean) => {
    visibility.mockReturnValue(visible ? 'visible' : 'hidden');
    hidden.mockReturnValue(!visible);
    await act(async () => {
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
    });
    await settle();
  };

  return {
    service,
    /**
     * Lets time pass and tells what the page asked, gave up and showed, from the end of the last
     * call on. It goes from timer to timer, so every change has its exact time.
     */
    async during(ms: number) {
      const lines: string[] = [];
      const until = Date.now() + ms;
      story(lines);
      while (Date.now() < until) {
        let due = false;
        const end = setTimeout(() => (due = true), until - Date.now());
        while (!due) {
          await act(async () => {
            await vi.advanceTimersToNextTimerAsync();
            // Lets everything this timer started run before the clock moves on.
            for (let turn = 0; turn < 3; turn += 1) await vi.advanceTimersByTimeAsync(0);
          });
          story(lines);
        }
        clearTimeout(end);
      }
      since = Date.now();
      return lines;
    },
    async press(label: string | RegExp) {
      await act(async () => fireEvent.click(screen.getByRole('button', { name: label })));
      await settle();
    },
    async type(text: string) {
      fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
        target: { value: text },
      });
      await settle();
    },
    /** Whether the page would send a message now. */
    async canSend() {
      const box = screen.queryByRole<HTMLTextAreaElement>('textbox', { name: 'Message' });
      if (!box || box.disabled || box.readOnly) return false;
      await this.type('A question');
      const send = document.querySelector<HTMLButtonElement>('.agent-composer [type="submit"]');
      const enabled = send !== null && !send.disabled && send.ariaDisabled !== 'true';
      await this.type('');
      return enabled;
    },
    async send() {
      await act(async () =>
        fireEvent.click(document.querySelector('.agent-composer [type="submit"]')!),
      );
      await settle();
    },
    async does(change: () => void) {
      await act(async () => change());
      await settle();
    },
    async open(next: Agent | 'home') {
      home = next === 'home';
      if (next !== 'home') agent = next;
      await update();
    },
    async point(at: Agent, active = true) {
      await act(async () => intentRef.current!(at, active));
      await settle();
    },
    async retire(value: SelectedRetiredAgent | undefined) {
      retired = value;
      await update();
    },
    hide: () => showTab(false),
    show: () => showTab(true),
    async focusWindow() {
      await act(async () => {
        fireEvent.focus(window);
      });
      await settle();
    },
    async setOnline(online: boolean) {
      await act(async () => window.dispatchEvent(new Event(online ? 'online' : 'offline')));
      await settle();
    },
    /** A page load: storage stays, everything in memory is new. */
    async reload() {
      view.unmount();
      service.endStreams();
      await settle();
      load();
      view = render(page());
      await settle();
    },
    /** Ends the page. A request that the service does not know would make the recording wrong. */
    close() {
      view.unmount();
      const unknown = [...service.state.unlisted];
      if (unknown.length) throw new Error(`Not answered by the fixture: ${unknown.join(', ')}`);
    },
  };
}

export type Stage = Awaited<ReturnType<typeof openStage>>;
