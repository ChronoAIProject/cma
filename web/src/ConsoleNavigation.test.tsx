import { files, environment, available } from './agent/AgentSidePanel.availability.fixture';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import type { User } from './auth/types';
import { Console } from './Console';
import { RouteNavigation } from './routing/RouteNavigation';
import type { AppRoute } from './routing/routes';
import { SIDEBAR_DEFAULT } from './shell/columns';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE, agentClient } from './test/agent';
import { consoleDraftFixture } from './test/consoleDraft.fixture';
import { prepareAgentRoute, renderAgentRoute } from './test/renderAgentRoute';

const OWNER: User = {
  id: 'owner',
  handle: 'Owner',
  visitor: false,
  capabilities: ['use_own_sandboxes'],
};

beforeAll(prepareAgentRoute);

afterEach(() => {
  vi.restoreAllMocks();
});

it.each([
  { width: 390, initialAgent: 'agt_1' },
  { width: 390, initialAgent: 'agt_2' },
  { width: 900, initialAgent: 'agt_1' },
  { width: 900, initialAgent: 'agt_2' },
  { width: 1440, initialAgent: 'agt_1' },
  { width: 1440, initialAgent: 'agt_2' },
])(
  'reveals the selected Agent at $width px from $initialAgent',
  async ({ width, initialAgent }) => {
    const matchMedia = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...matchMedia(query),
      matches: query === '(min-width: 1024px)' && width >= 1024,
    }));
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      width,
      height: 844,
    } as DOMRect);
    const actor = userEvent.setup();
    const onNavigate = vi.fn();
    const runAgent = vi.fn();
    const client = agentClient({
      readAgent: async (id) => ({
        ...AGENT_DETAIL,
        id,
        title: id === 'agt_1' ? 'Agent one' : 'Agent two',
        worktree: { ...AGENT_DETAIL.worktree, agentId: id },
      }),
      readAgentTranscript: async (id) => ({ ...AGENT_TRANSCRIPT, agentId: id }),
      readAgentUsage: async (id) => ({ ...AGENT_USAGE, agentId: id }),
      runAgent,
    });
    function NavigableConsole() {
      const [route, setRoute] = useState<AppRoute>({ kind: 'agent', agentId: initialAgent });
      return (
        <CmaClientProvider client={client}>
          <Console
            user={OWNER}
            route={route}
            onNavigate={(next) => {
              onNavigate(next);
              setRoute(next);
            }}
            onSignOut={vi.fn()}
          />
        </CmaClientProvider>
      );
    }
    render(<NavigableConsole />);
    expect(
      await screen.findByRole('heading', {
        name: initialAgent === 'agt_1' ? 'Agent one' : 'Agent two',
      }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
    if (initialAgent === 'agt_1') {
      await actor.type(screen.getByRole('textbox', { name: 'Message' }), 'Keep this draft');
    }
    if (width < 640) {
      await actor.click(screen.getByRole('button', { name: 'Show navigation' }));
    }
    const frame = document.querySelector('.frame') as HTMLElement;
    if (width === 390) {
      expect(frame).toHaveAttribute('data-sidebar-overlay');
      expect(document.querySelector('.frame__center')).toHaveAttribute('inert');
    }
    await actor.click(await screen.findByRole('link', { name: /Agent one/ }));

    expect(onNavigate).toHaveBeenCalledExactlyOnceWith({ kind: 'agent', agentId: 'agt_1' });
    expect(await screen.findByRole('heading', { name: 'Agent one' })).toBeInTheDocument();
    expect(frame).not.toHaveAttribute('data-sidebar-overlay');
    await waitFor(() =>
      expect(frame.style.gridTemplateColumns.split(' ')[0]).toBe(
        `${width < 640 ? 0 : SIDEBAR_DEFAULT}px`,
      ),
    );
    expect(
      screen.getByRole('button', { name: width < 640 ? 'Show navigation' : 'Hide navigation' }),
    ).toBeInTheDocument();
    expect(screen.getByText('The repository is ready.')).toBeInTheDocument();
    if (initialAgent === 'agt_1') {
      expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue('Keep this draft');
    }
    expect(runAgent).not.toHaveBeenCalled();
  },
);
it('keeps the conversation mounted through explicit panel choices and resets on navigation', async () => {
  const actor = userEvent.setup();
  const runAgent = vi.fn();
  const client = agentClient({
    readAgent: async (id) => ({ ...AGENT_DETAIL, id, desktop: id === 'agt_1' }),
    readAgentTranscript: async (id) => ({ ...AGENT_TRANSCRIPT, agentId: id }),
    readAgentUsage: async (id) => ({ ...AGENT_USAGE, agentId: id }),
    runAgent,
  });
  const draw = (agentId: string) => (
    <CmaClientProvider client={client}>
      <Console
        user={OWNER}
        route={{ kind: 'agent', agentId }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => render(draw('agt_1')));
  const history = await screen.findByText('The repository is ready.');
  const composer = screen.getByRole('textbox', { name: 'Message' });
  await actor.type(composer, 'Keep this unsent draft');
  const scroll = document.querySelector('.agent-surface__conversation')!;
  Object.defineProperties(scroll, {
    scrollHeight: { value: 2000 },
    clientHeight: { value: 400 },
  });
  scroll.scrollTop = 1600;
  fireEvent.scroll(scroll);
  scroll.scrollTop = 100;
  fireEvent.scroll(scroll);
  const expectConversation = () => {
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    expect(composer).toHaveValue('Keep this unsent draft');
    expect(screen.getByText('The repository is ready.')).toBe(history);
    expect(document.querySelector('.agent-surface__conversation')).toBe(scroll);
    expect(scroll.scrollTop).toBe(100);
  };
  await actor.click(screen.getByRole('button', { name: 'Show Agent computer' }));
  expect(await screen.findByRole('complementary', { name: 'Agent computer' })).toBeVisible();
  expectConversation();
  view.rerender(draw('agt_1'));
  expect(screen.getByRole('complementary', { name: 'Agent computer' })).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Close computer' }));
  await actor.click(screen.getByRole('button', { name: 'Show Agent computer' }));
  await actor.click(screen.getByRole('tab', { name: 'Files' }));
  expectConversation();
  await actor.click(screen.getByRole('button', { name: 'Close computer' }));
  fireEvent(window, new Event('resize'));
  fireEvent(window, new Event('focus'));
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  expectConversation();
  await actor.click(screen.getByRole('button', { name: 'Show Agent computer' }));
  view.rerender(draw('agt_2'));
  await screen.findByText('The repository is ready.');
  expect(screen.queryByRole('button', { name: 'Show Agent computer' })).toBeNull();
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  view.rerender(draw('agt_1'));
  await screen.findByText('The repository is ready.');
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Message' })).toHaveValue('Keep this unsent draft');
  expect(runAgent).not.toHaveBeenCalled();
});

it('restores the selected Desktop Screen after a trip to Usage', async () => {
  const actor = userEvent.setup();
  const client = agentClient({ readAgent: async () => ({ ...AGENT_DETAIL, desktop: true }) });
  const agentRoute = { kind: 'agent', agentId: 'agt_1' } satisfies AppRoute;
  const draw = (route: AppRoute) => (
    <CmaClientProvider client={client}>
      <RouteNavigation route={route} backgroundRoute={agentRoute}>
        <Console
          user={OWNER}
          route={agentRoute}
          visible={route.kind === 'agent'}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
      </RouteNavigation>
    </CmaClientProvider>
  );
  const view = await renderAgentRoute(() => render(draw(agentRoute)));
  await actor.click(await screen.findByRole('button', { name: 'Show Agent computer' }));
  const computer = () => within(screen.getByRole('complementary', { name: 'Agent computer' }));
  expect(computer().getByRole('tab', { name: 'Screen' })).toHaveAttribute('aria-selected', 'true');

  view.rerender(draw({ kind: 'usage' }));
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /^(Show|Hide) Agent computer$/ })).toBeNull();

  view.rerender(draw(agentRoute));
  expect(computer().getByRole('tab', { name: 'Screen' })).toHaveAttribute('aria-selected', 'true');
});

it.each([
  ['Screen', 'Show Agent computer', true],
  ['Files', 'Show Agent files', false],
])('returns keyboard focus to the opener when closing %s', async (tab, openerName, desktop) => {
  const actor = userEvent.setup();
  const fixture = consoleDraftFixture({
    readAgent: async () => ({ ...AGENT_DETAIL, desktop }),
    files: files(async () => ({ ...environment, files: available })),
  });
  await renderAgentRoute(() => render(fixture.show()));
  const opener = await screen.findByRole('button', { name: openerName });
  opener.focus();
  await actor.keyboard('{Enter}');
  const computer = within(screen.getByRole('complementary', { name: 'Agent computer' }));
  const selected = computer.getByRole('tab', { name: tab });
  selected.focus();
  await actor.keyboard('{Enter}');
  computer.getByRole('button', { name: 'Close computer' }).focus();
  await actor.keyboard('{Enter}');
  expect(opener).toHaveAccessibleName(openerName);
  expect(opener).toHaveFocus();
  await actor.tab();
  expect(screen.getByRole('button', { name: 'Share' })).toHaveFocus();
  await actor.tab();
  expect(screen.getByRole('button', { name: 'More Agent actions' })).toHaveFocus();
});

import './test/connectedAccounts';
