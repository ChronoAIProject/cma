import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { consoleLinks } from '../ConsoleLinks';
import { setAppearance, storedAppearance } from '../theme/appearance';
import { Sidebar } from './Sidebar';
import { IconGoalOutline16 } from '../ui/icons';

afterEach(() => setAppearance('system'));

it.each([true, false])(
  'retains the home link, services and account across collapse with creation %s',
  (creates) => {
    const draw = (collapsed: boolean, status: string) => (
      <Sidebar
        collapsed={collapsed}
        onToggleCollapsed={vi.fn()}
        account={<span>Account</span>}
        links={consoleLinks({ kind: 'agent_manager' }, {})}
        navigation={<span>{status}</span>}
        newAgent={creates ? { onCreate: vi.fn() } : undefined}
      />
    );
    const { rerender } = render(draw(false, 'Active'));
    for (const [collapsed, status] of [
      [false, 'Saving progress'],
      [true, 'Finishing save'],
      [false, 'Active'],
    ] as const) {
      rerender(draw(collapsed, status));
      const home = screen.getByRole('link', { name: 'CMA home' });
      expect(home.querySelector('img')).toHaveAttribute('width', collapsed ? '32' : '128');
      expect(screen.getByRole('link', { name: 'Event Gateway' })).toBeInTheDocument();
      expect(screen.getByText('Account')).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'New agent' }) !== null).toBe(creates);
    }
    expect(screen.getByText('Active')).toBeInTheDocument();
  },
);

it('keeps New agent separate from sidebar collapse', async () => {
  const onCreate = vi.fn();
  const onToggleCollapsed = vi.fn();
  const actor = userEvent.setup();
  render(
    <Sidebar
      collapsed={false}
      onToggleCollapsed={onToggleCollapsed}
      account={<span>Account</span>}
      newAgent={{ onCreate }}
    />,
  );
  await actor.click(screen.getByRole('button', { name: 'New agent' }));
  expect(onCreate).toHaveBeenCalledOnce();
  expect(onToggleCollapsed).not.toHaveBeenCalled();
  await actor.click(screen.getByRole('button', { name: 'Hide navigation' }));
  expect(onToggleCollapsed).toHaveBeenCalledOnce();
});

const unavailableReason = 'Switch to Personal to create an Agent.';

it('shows the New agent explanation before focus and keeps it visible on keyboard interaction', async () => {
  const onCreate = vi.fn();
  const actor = userEvent.setup();
  render(
    <Sidebar collapsed={false} account="Account" newAgent={{ onCreate, unavailableReason }} />,
  );
  const button = screen.getByRole('button', { name: 'New agent' });
  const helper = screen.getByText(unavailableReason, { selector: 'p' });
  expect(helper).toBeVisible();
  expect(button).toHaveAccessibleDescription(unavailableReason);
  expect(button).toHaveAttribute('aria-disabled', 'true');
  await actor.tab();
  await actor.tab();
  expect(button).toHaveFocus();
  await actor.keyboard('{Enter} {Escape}');
  expect(button).toHaveFocus();
  expect(helper).toBeVisible();
  expect(onCreate).not.toHaveBeenCalled();
});

it('keeps the inline explanation visible on touch and clears it when creation is available', async () => {
  const onCreate = vi.fn();
  const actor = userEvent.setup();
  const draw = (reason?: string) => (
    <Sidebar
      collapsed={false}
      account="Account"
      newAgent={{ onCreate, unavailableReason: reason }}
    />
  );
  const { rerender } = render(draw(unavailableReason));
  const button = screen.getByRole('button', { name: 'New agent' });
  const helper = screen.getByText(unavailableReason, { selector: 'p' });
  expect(helper).toBeVisible();
  await actor.pointer({ keys: '[TouchA]', target: button });
  expect(helper).toBeVisible();
  expect(onCreate).not.toHaveBeenCalled();
  rerender(draw());
  expect(screen.queryByText(unavailableReason)).not.toBeInTheDocument();
  expect(button).not.toHaveAccessibleDescription();
  await actor.click(button);
  expect(onCreate).toHaveBeenCalledOnce();
});

it('shows concise inline guidance with the full accessible refusal', () => {
  const refusal = 'You don’t have access to this view. Open Agent Manager to create an Agent.';
  const guidance = 'Open Agent Manager to create an Agent.';
  render(
    <Sidebar
      collapsed={false}
      account="Account"
      newAgent={{ onCreate: vi.fn(), unavailableReason: refusal, inlineGuidance: guidance }}
    />,
  );
  expect(screen.getByText(guidance, { exact: true })).toBeVisible();
  expect(screen.queryByText(refusal, { exact: true, selector: 'p' })).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent(refusal);
  expect(screen.getByRole('button', { name: 'New agent' })).toHaveAccessibleDescription(refusal);
});

it('opens search and follows navigation links without reloading', async () => {
  const onSearch = vi.fn();
  const onNavigate = vi.fn();
  const actor = userEvent.setup();
  render(
    <Sidebar
      collapsed={false}
      onToggleCollapsed={vi.fn()}
      account={<span>Account</span>}
      onSearch={onSearch}
      onNavigate={onNavigate}
      links={[
        {
          id: 'triggers',
          label: 'Triggers',
          icon: <IconGoalOutline16 />,
          route: { kind: 'triggers' },
          current: true,
        },
      ]}
    />,
  );
  await actor.click(screen.getByRole('button', { name: 'Search' }));
  expect(onSearch).toHaveBeenCalledOnce();
  const triggers = screen.getByRole('link', { name: 'Triggers' });
  expect(triggers).toHaveAttribute('href', '/triggers/manage');
  expect(triggers).toHaveAttribute('aria-current', 'page');
  await actor.click(triggers);
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'triggers' });
});

it('leaves a modified click on a navigation link to the browser', () => {
  const onNavigate = vi.fn();
  render(
    <Sidebar
      collapsed={false}
      onToggleCollapsed={vi.fn()}
      account={<span>Account</span>}
      onNavigate={onNavigate}
      links={[
        {
          id: 'triggers',
          label: 'Triggers',
          icon: <IconGoalOutline16 />,
          route: { kind: 'triggers' },
          current: false,
        },
      ]}
    />,
  );
  const link = screen.getByRole('link', { name: 'Triggers' });
  const event = new MouseEvent('click', { bubbles: true, cancelable: true, metaKey: true });
  link.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(false);
  expect(onNavigate).not.toHaveBeenCalled();
  expect(link).not.toHaveAttribute('aria-current');
});

it('keeps navigation mounted across collapse', async () => {
  const draw = (collapsed: boolean) => (
    <Sidebar
      collapsed={collapsed}
      onToggleCollapsed={vi.fn()}
      account={<span>Account</span>}
      navigation={<input aria-label="Navigation draft" defaultValue="retained" />}
    />
  );
  const actor = userEvent.setup();
  const { rerender } = render(draw(false));
  const draft = screen.getByRole('textbox', { name: 'Navigation draft' });
  await actor.type(draft, ' state');
  rerender(draw(true));
  expect(draft).toBeInTheDocument();
  expect(draft).not.toBeVisible();
  rerender(draw(false));
  expect(screen.getByRole('textbox', { name: 'Navigation draft' })).toBe(draft);
  expect(draft).toHaveValue('retained state');
});

it('keeps the plain action rows in the tab order and operable from the keyboard', async () => {
  const onCreate = vi.fn();
  const onSearch = vi.fn();
  const actor = userEvent.setup();
  const draw = (unavailableReason?: string, checking = false) => (
    <Sidebar
      collapsed={false}
      onToggleCollapsed={vi.fn()}
      account={<span>Account</span>}
      newAgent={{ onCreate, unavailableReason, checking }}
      onSearch={onSearch}
    />
  );
  const { rerender } = render(draw());
  const create = screen.getByRole('button', { name: 'New agent' });
  const search = screen.getByRole('button', { name: 'Search' });
  create.focus();
  await actor.keyboard('{Enter}');
  expect(onCreate).toHaveBeenCalledOnce();
  await actor.tab();
  expect(search).toHaveFocus();
  await actor.keyboard(' ');
  expect(onSearch).toHaveBeenCalledOnce();
  // A pending check keeps the action and its accessible help in place.
  rerender(draw('Checking your access.', true));
  await actor.tab({ shift: true });
  expect(create).toHaveFocus();
  expect(create).toHaveAttribute('aria-busy', 'true');
  expect(create).toHaveAccessibleDescription('Checking your access.');
  expect(screen.getByText('Checking your access.', { selector: 'p' })).toBeVisible();
  await actor.keyboard('{Enter}');
  expect(onCreate).toHaveBeenCalledOnce();
});

it('keeps the same quiet entry and focus through an access check', async () => {
  const onCreate = vi.fn();
  const actor = userEvent.setup();
  const draw = (checking = false, unavailableReason?: string) => (
    <Sidebar
      collapsed={false}
      account="Account"
      newAgent={{ checking, unavailableReason, onCreate }}
    />
  );
  const view = render(draw(true));
  const entry = screen.getByRole('button', { name: 'New agent' });
  expect(entry).toHaveClass('button--quiet');
  expect(entry).toHaveAttribute('aria-busy', 'true');
  expect(entry).toHaveAttribute('aria-disabled', 'true');
  expect(entry).toHaveAccessibleDescription('Checking access.');
  entry.focus();
  await actor.keyboard('{Enter} ');
  expect(onCreate).not.toHaveBeenCalled();

  view.rerender(draw());
  expect(screen.getByRole('button', { name: 'New agent' })).toBe(entry);
  expect(entry).toHaveFocus();
  expect(entry).not.toHaveAttribute('aria-busy');
  expect(screen.getByRole('status')).toHaveTextContent('You can now create an agent.');
  await actor.keyboard(' ');
  expect(onCreate).toHaveBeenCalledOnce();

  view.rerender(draw(false, 'Switch to Personal to create an Agent.'));
  expect(entry).toHaveFocus();
  expect(entry).toHaveAccessibleDescription('Switch to Personal to create an Agent.');
  expect(screen.getByRole('status')).toHaveTextContent('Switch to Personal to create an Agent.');
  await actor.keyboard('{Enter} ');
  expect(onCreate).toHaveBeenCalledOnce();
});

it('keeps the Gateway creation action in the shared top row through collapse', async () => {
  const onCreate = vi.fn();
  const draw = (collapsed: boolean) => (
    <Sidebar
      collapsed={collapsed}
      account={<span>Account</span>}
      newAgent={{ label: 'New channel', icon: <IconGoalOutline16 />, onCreate }}
      navigation={<span>Channels</span>}
    />
  );
  const { rerender } = render(draw(false));
  const action = screen.getByRole('button', { name: 'New channel' });
  expect(action.closest('.sidebar__actions')).not.toBeNull();
  expect(action.querySelector('svg')).not.toBeNull();
  rerender(draw(true));
  expect(screen.getByRole('button', { name: 'New channel' })).toHaveAttribute(
    'title',
    'New channel',
  );
  await userEvent.click(screen.getByRole('button', { name: 'New channel' }));
  expect(onCreate).toHaveBeenCalledOnce();
});

it('styles an active New agent action without aria-current and renders the platform search shortcut as a kbd', () => {
  const view = render(
    <Sidebar
      collapsed={false}
      account="Account"
      onSearch={vi.fn()}
      newAgent={{ active: true, onCreate: vi.fn() }}
    />,
  );
  const activeButton = screen.getByRole('button', { name: 'New agent' });
  expect(activeButton).toHaveAttribute('type', 'button');
  expect(activeButton).toHaveClass('button--quiet');
  expect(activeButton).not.toHaveAttribute('aria-current');
  const search = screen.getByRole('button', { name: 'Search' });
  expect(search.querySelector('kbd')).toHaveTextContent(/⌘K|Ctrl K/);

  view.rerender(
    <Sidebar collapsed account="Account" newAgent={{ active: true, onCreate: vi.fn() }} />,
  );
  const collapsedActive = screen.getByRole('button', { name: 'New agent' });
  expect(collapsedActive).toHaveClass('button--quiet');
  expect(collapsedActive).not.toHaveAttribute('aria-current');

  view.rerender(<Sidebar collapsed={false} account="Account" newAgent={{ onCreate: vi.fn() }} />);
  const idleButton = screen.getByRole('button', { name: 'New agent' });
  expect(idleButton).toHaveClass('button--quiet');
  expect(idleButton).not.toHaveAttribute('aria-current');
});

it('keeps current page links highlighted without adding a Settings destination', async () => {
  const onNavigate = vi.fn();
  render(
    <Sidebar
      collapsed={false}
      account="Account"
      onNavigate={onNavigate}
      links={consoleLinks({ kind: 'artifacts' }, { triggers: true, artifacts: true })}
    />,
  );
  const artifacts = screen.getByRole('link', { name: 'Artifacts' });
  expect(artifacts).toHaveAttribute('aria-current', 'page');
  expect(artifacts).toHaveClass('sidebar__link');
  expect(artifacts.querySelector('svg')).not.toBeNull();
  expect(screen.queryByRole('link', { name: 'Operations' })).not.toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'Settings' })).not.toBeInTheDocument();
  await userEvent.click(artifacts);
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'artifacts' });
});

it('places allowed services between the Agent list and Account', () => {
  render(
    <Sidebar
      collapsed={false}
      account={<button type="button">Account</button>}
      navigation={<button type="button">Example Agent</button>}
      links={consoleLinks(
        { kind: 'operations' },
        { operations: true, artifacts: true, triggers: true },
      )}
    />,
  );
  const services = screen.getByRole('navigation', { name: 'Services' });
  const agent = screen.getByRole('button', { name: 'Example Agent' });
  const account = screen.getByRole('button', { name: 'Account' });
  expect(agent.compareDocumentPosition(services) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(services.compareDocumentPosition(account) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(screen.getAllByRole('link').map((link) => link.getAttribute('aria-label'))).toEqual([
    'CMA home',
    'Artifacts',
    'Triggers',
    'Operations',
    'Event Gateway',
  ]);
  expect(screen.getByRole('link', { name: 'Operations' })).toHaveAttribute('aria-current', 'page');
});

it('switches the applied appearance in one click and persists the choice', async () => {
  setAppearance('light');
  render(<Sidebar collapsed={false} account="Account" />);
  const dark = screen.getByRole('button', { name: 'Switch to dark theme' });
  await userEvent.click(dark);
  expect(storedAppearance()).toBe('dark');
  expect(document.body).toHaveAttribute('data-ds-dark-theme');
  const light = screen.getByRole('button', { name: 'Switch to light theme' });
  expect(light).toHaveFocus();
  await userEvent.click(light);
  expect(storedAppearance()).toBe('light');
  expect(document.body).not.toHaveAttribute('data-ds-dark-theme');
});
