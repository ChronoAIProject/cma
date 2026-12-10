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
