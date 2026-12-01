import { useState } from 'react';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { NavigationFilters, type NavigationView } from './NavigationFilters';
import { expandNavigationFilters } from '../test/select';

function Filters({
  initialView = 'sandbox',
  initialStatus = 'all',
  initialScopeActive = false,
  closeOnClear = false,
}: {
  readonly initialView?: NavigationView;
  readonly initialStatus?: string;
  readonly initialScopeActive?: boolean;
  readonly closeOnClear?: boolean;
} = {}) {
  const [view, setView] = useState<NavigationView>(initialView);
  const [status, setStatus] = useState(initialStatus);
  const [scopeActive, setScopeActive] = useState(initialScopeActive);
  const [open, setOpen] = useState(false);
  return (
    <NavigationFilters
      view={view}
      onView={setView}
      status={status}
      onStatus={setStatus}
      scopeActive={scopeActive}
      scopeSummary={scopeActive ? 'Shared' : undefined}
      open={open}
      onOpenChange={setOpen}
      onClear={() => {
        setStatus('all');
        setScopeActive(false);
        if (closeOnClear) setOpen(false);
      }}
    />
  );
}

it('offers distinct startup states and names the selected state in the summary', async () => {
  render(<Filters />);
  const user = userEvent.setup();
  await expandNavigationFilters(user);
  for (const label of ['Provisioning', 'Installing', 'Updating runtime', 'Updating access']) {
    const picker = screen.getByRole('button', { name: 'Sandbox status filter' });
    await user.click(picker);
    const menu = within(screen.getByRole('menu', { name: 'Sandbox status filter' }));
    expect(menu.getAllByRole('menuitemradio', { name: 'Provisioning' })).toHaveLength(1);
    expect(menu.getAllByRole('menuitemradio', { name: 'Installing' })).toHaveLength(1);
    expect(menu.getAllByRole('menuitemradio', { name: 'Updating runtime' })).toHaveLength(1);
    expect(menu.getAllByRole('menuitemradio', { name: 'Updating access' })).toHaveLength(1);
    expect(menu.queryByRole('menuitemradio', { name: 'Starting' })).not.toBeInTheDocument();
    await user.click(menu.getByRole('menuitemradio', { name: label }));
    expect(picker).toHaveTextContent(label);
    expect(screen.getByRole('button', { name: 'Filter' })).toHaveAccessibleDescription(label);
  }
});

it.each([
  { view: 'sandbox' as const, trigger: 'Enter', pickerName: 'Sandbox status filter' },
  { view: 'sandbox' as const, trigger: 'Space', pickerName: 'Sandbox status filter' },
  { view: 'sandbox' as const, trigger: 'click', pickerName: 'Sandbox status filter' },
  { view: 'agent' as const, trigger: 'Enter', pickerName: 'Agent status filter' },
])(
  'moves focus to $pickerName instead of document.body when Clear filters is activated via $trigger',
  async ({ view, trigger, pickerName }) => {
    render(
      <Filters
        initialView={view}
        initialStatus={view === 'sandbox' ? 'paused' : 'working'}
        initialScopeActive
      />,
    );
    const user = userEvent.setup();
    await expandNavigationFilters(user);
    const clear = screen.getByRole('button', { name: 'Clear filters' });
    if (trigger === 'click') {
      await user.click(clear);
    } else {
      clear.focus();
      expect(clear).toHaveFocus();
      await user.keyboard(trigger === 'Enter' ? '{Enter}' : ' ');
    }
    const picker = screen.getByRole('button', { name: pickerName });
    expect(screen.queryByRole('button', { name: 'Clear filters' })).not.toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Navigation filters' })).toBeVisible();
    expect(picker).toHaveTextContent('All statuses');
    expect(document.activeElement).not.toBe(document.body);
    expect(picker).toHaveFocus();
  },
);

it('falls back to the Filter toggle if clearing also closes the filter panel', async () => {
  render(<Filters initialView="sandbox" initialStatus="paused" closeOnClear />);
  const user = userEvent.setup();
  await expandNavigationFilters(user);
  const clear = screen.getByRole('button', { name: 'Clear filters' });
  clear.focus();
  await user.keyboard('{Enter}');
  expect(screen.queryByRole('button', { name: 'Clear filters' })).not.toBeInTheDocument();
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getByRole('button', { name: 'Filter' })).toHaveFocus();
});
