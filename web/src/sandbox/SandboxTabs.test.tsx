import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { stubHorizontalStripLayout } from '../test/horizontalStrip';
import { SandboxTabs } from './SandboxTabs';
import type { SandboxTab } from './sandboxTabRoute';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function Lazy({ onMount }: { readonly onMount: () => void }) {
  onMount();
  return <p>Activity content</p>;
}

function Harness({ onLazyMount = () => {} }: { readonly onLazyMount?: () => void }) {
  const [selected, setSelected] = useState<SandboxTab>('overview');
  return (
    <SandboxTabs
      label="Sandbox sections"
      selected={selected}
      onSelect={setSelected}
      tabs={[
        { id: 'overview', label: 'Overview', content: <p>Overview content</p> },
        { id: 'workspaces', label: 'Workspaces', content: <p>Workspaces content</p> },
        { id: 'access', label: 'Access', content: <input aria-label="Draft scope" /> },
        { id: 'activity', label: 'Activity', content: <Lazy onMount={onLazyMount} />, lazy: true },
      ]}
    />
  );
}

it('names the tablist and links each selected tab to its panel', async () => {
  const user = userEvent.setup();
  render(<Harness />);
  expect(screen.getByRole('tablist', { name: 'Sandbox sections' })).toBeInTheDocument();
  expect(screen.getByRole('tabpanel', { name: 'Overview' })).toHaveTextContent('Overview content');
  for (const tab of screen.getAllByRole('tab')) {
    await user.click(tab);
    expect(tab).toHaveAttribute('aria-selected', 'true');
    const panel = screen.getByRole('tabpanel', { name: tab.textContent ?? '' });
    expect(tab).toHaveAttribute('aria-controls', panel.id);
    expect(panel).toHaveAttribute('aria-labelledby', tab.id);
    expect(screen.getAllByRole('tabpanel')).toHaveLength(1);
  }
});

it('moves and selects with arrow keys, wraps at the ends, and keeps one tab stop', async () => {
  const user = userEvent.setup();
  render(<Harness />);
  const tab = (name: string) => screen.getByRole('tab', { name });
  await user.tab();
  expect(tab('Overview')).toHaveFocus();
  await user.keyboard('{ArrowRight}');
  expect(tab('Workspaces')).toHaveAttribute('aria-selected', 'true');
  expect(tab('Workspaces')).toHaveFocus();
  expect(tab('Workspaces')).toHaveAttribute('tabindex', '0');
  expect(tab('Overview')).toHaveAttribute('tabindex', '-1');
  await user.keyboard('{ArrowLeft}');
  await user.keyboard('{ArrowLeft}');
  expect(tab('Activity')).toHaveAttribute('aria-selected', 'true');
  await user.keyboard('{ArrowRight}');
  expect(tab('Overview')).toHaveFocus();
  await user.keyboard('{End}');
  expect(tab('Activity')).toHaveFocus();
  await user.keyboard('{Home}');
  expect(tab('Overview')).toHaveAttribute('aria-selected', 'true');
  await user.keyboard('{Enter}');
  expect(tab('Overview')).toHaveAttribute('aria-selected', 'true');
});

it('keeps hidden panels mounted so unsaved input survives switching tabs', () => {
  render(<Harness />);
  fireEvent.click(screen.getByRole('tab', { name: 'Access' }));
  fireEvent.change(screen.getByRole('textbox', { name: 'Draft scope' }), {
    target: { value: 'github' },
  });
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(screen.queryByRole('textbox', { name: 'Draft scope' })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('tab', { name: 'Access' }));
  expect(screen.getByRole('textbox', { name: 'Draft scope' })).toHaveValue('github');
});

it('renders a lazy panel only once it is first opened, then keeps it', () => {
  const mounted = vi.fn();
  render(<Harness onLazyMount={mounted} />);
  expect(screen.queryByText('Activity content')).not.toBeInTheDocument();
  expect(mounted).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('tab', { name: 'Activity' }));
  expect(screen.getByText('Activity content')).toBeVisible();
  fireEvent.click(screen.getByRole('tab', { name: 'Overview' }));
  expect(screen.getByText('Activity content')).not.toBeVisible();
});

it('reveals the selected tab on external selection, keyboard navigation, and narrow resize', async () => {
  const user = userEvent.setup();
  const resizeCallbacks = new Set<() => void>();
  const nextFrame = () =>
    act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  vi.stubGlobal(
    'ResizeObserver',
    class implements ResizeObserver {
      constructor(private readonly callback: ResizeObserverCallback) {}
      private readonly deliver = () => this.callback([], this);
      observe() {
        resizeCallbacks.add(this.deliver);
      }
      unobserve() {}
      disconnect() {
        resizeCallbacks.delete(this.deliver);
      }
    },
  );
  const layout = stubHorizontalStripLayout({
    containerSelector: '.sandbox-tabs__list',
    left: 16,
    clientWidth: 333,
    itemWidths: {
      Overview: 95,
      Workspaces: 112,
      Access: 80,
      Activity: 85,
    },
  });
  try {
    const tabs = [
      { id: 'overview' as const, label: 'Overview', content: <p>Overview content</p> },
      { id: 'workspaces' as const, label: 'Workspaces', content: <p>Workspaces content</p> },
      { id: 'access' as const, label: 'Access', content: <p>Access content</p> },
      { id: 'activity' as const, label: 'Activity', content: <p>Activity content</p> },
    ];
    const onSelect = vi.fn();
    const { rerender } = render(
      <SandboxTabs label="Sandbox sections" selected="overview" onSelect={onSelect} tabs={tabs} />,
    );
    const list = screen.getByRole('tablist', { name: 'Sandbox sections' });
    // React Aria assigns scrollLeft directly in tests. The browser clamps the
    // assignment to the strip's scroll range, while jsdom stores it as given.
    let scrollLeft = list.scrollLeft;
    Object.defineProperty(list, 'scrollLeft', {
      get: () => scrollLeft,
      set: (value: number) => {
        scrollLeft = Math.max(0, Math.min(value, list.scrollWidth - list.clientWidth));
      },
    });
    const activity = screen.getByRole('tab', { name: 'Activity' });
    const overview = screen.getByRole('tab', { name: 'Overview' });
    expect(list.scrollLeft).toBe(0);
    expect(activity.getBoundingClientRect().right).toBeGreaterThan(
      list.getBoundingClientRect().right,
    );

    // External selection (e.g. View progress) reveals Activity without vertical scrolling.
    rerender(
      <SandboxTabs label="Sandbox sections" selected="activity" onSelect={onSelect} tabs={tabs} />,
    );
    expect(list.scrollLeft).toBe(39);
    expect(activity.getBoundingClientRect().right).toBeLessThanOrEqual(
      list.getBoundingClientRect().right,
    );
    expect(activity.getBoundingClientRect().left).toBeGreaterThanOrEqual(
      list.getBoundingClientRect().left,
    );

    // Keyboard Home wraps back to Overview and reveals the left edge.
    act(() => activity.focus());
    await user.keyboard('{Home}');
    expect(onSelect).toHaveBeenCalledWith('overview');
    rerender(
      <SandboxTabs label="Sandbox sections" selected="overview" onSelect={onSelect} tabs={tabs} />,
    );
    await nextFrame();
    expect(list.scrollLeft).toBe(0);
    expect(overview.getBoundingClientRect().left).toBeGreaterThanOrEqual(
      list.getBoundingClientRect().left,
    );

    // Keyboard End jumps to Activity and reveals it again.
    act(() => overview.focus());
    await user.keyboard('{End}');
    expect(onSelect).toHaveBeenCalledWith('activity');
    rerender(
      <SandboxTabs label="Sandbox sections" selected="activity" onSelect={onSelect} tabs={tabs} />,
    );
    await nextFrame();
    expect(list.scrollLeft).toBe(39);

    // Widening then narrowing via ResizeObserver keeps the selected tab revealed.
    layout.setClientWidth(500);
    list.scrollLeft = 0;
    act(() => {
      for (const callback of resizeCallbacks) callback();
    });
    expect(list.scrollLeft).toBe(0);

    layout.setClientWidth(333);
    act(() => {
      for (const callback of resizeCallbacks) callback();
    });
    expect(list.scrollLeft).toBe(39);
  } finally {
    layout.restore();
  }
});
