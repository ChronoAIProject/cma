import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { SectionNavigation } from './SectionNavigation';

it('exposes native section links in order with one current page and native modified clicks', async () => {
  const navigate = vi.fn();
  render(
    <SectionNavigation
      label="Categories"
      current="limits"
      items={[
        { id: 'pools', label: 'Pools', href: '#pools' },
        { id: 'limits', label: 'Limits', href: '#limits' },
      ]}
      onNavigate={navigate}
    />,
  );
  const links = within(screen.getByRole('navigation', { name: 'Categories' })).getAllByRole('link');
  expect(links[0]).toHaveAttribute('href', '#pools');
  expect(links[0]).not.toHaveAttribute('aria-current');
  expect(links[1]).toHaveAttribute('aria-current', 'page');
  const user = userEvent.setup();
  await user.tab();
  expect(links[0]).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(navigate).toHaveBeenCalledExactlyOnceWith('#pools');
  expect(fireEvent.click(links[1]!, { ctrlKey: true })).toBe(true);
  expect(navigate).toHaveBeenCalledTimes(1);
  await user.tab();
  expect(links[1]).toHaveFocus();
});

const tree = [
  {
    id: 'pools',
    label: 'Pools',
    href: '#pools',
    children: [{ id: 'size', label: 'Size', href: '#size' }],
  },
  {
    id: 'limits',
    label: 'Limits',
    href: '#limits',
    children: [
      { id: 'users', label: 'Users', href: '#users' },
      { id: 'visitors', label: 'Visitors', href: '#visitors' },
    ],
  },
];

it('lists second-level links only under the current section, nested in its list item', () => {
  render(
    <SectionNavigation label="Categories" current="limits" items={tree} onNavigate={vi.fn()} />,
  );
  const nav = screen.getByRole('navigation', { name: 'Categories' });
  expect(
    within(nav)
      .getAllByRole('link')
      .map(({ textContent }) => textContent),
  ).toEqual(['Pools', 'Limits', 'Users', 'Visitors']);
  const limits = within(nav).getByRole('link', { name: 'Limits' });
  const nested = within(nav).getByRole('list', { name: 'Limits' });
  expect(nested.parentElement).toBe(limits.parentElement);
  expect(within(nav).queryByRole('list', { name: 'Pools' })).toBeNull();
  expect(within(nav).getAllByRole('link', { current: 'page' })).toEqual([limits]);
});

it('marks only the selected second-level link current and navigates back to its section', async () => {
  const navigate = vi.fn();
  render(
    <SectionNavigation label="Categories" current="visitors" items={tree} onNavigate={navigate} />,
  );
  const nav = screen.getByRole('navigation', { name: 'Categories' });
  expect(within(nav).getAllByRole('link', { current: 'page' })).toEqual([
    within(nav).getByRole('link', { name: 'Visitors' }),
  ]);
  expect(within(nav).getByRole('link', { name: 'Limits' })).not.toHaveAttribute('aria-current');
  expect(within(nav).queryByRole('link', { name: 'Size' })).toBeNull();
  const user = userEvent.setup();
  await user.click(within(nav).getByRole('link', { name: 'Visitors' }));
  expect(navigate).not.toHaveBeenCalled();
  await user.click(within(nav).getByRole('link', { name: 'Users' }));
  expect(navigate).toHaveBeenLastCalledWith('#users');
  await user.click(within(nav).getByRole('link', { name: 'Limits' }));
  expect(navigate).toHaveBeenLastCalledWith('#limits');
  expect(navigate).toHaveBeenCalledTimes(2);
});
