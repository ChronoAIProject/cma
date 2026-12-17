import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { GatewayWelcome } from './GatewayWelcome';

it.each(['channel', 'consumer'] as const)(
  'keeps the %s welcome status line and create control as loading settles and restarts',
  (kind) => {
    const onCreate = vi.fn();
    const { container, rerender } = render(
      <GatewayWelcome kind={kind} loading onCreate={onCreate} />,
    );
    const welcome = within(container);
    const message = `Loading ${kind}s…`;
    const create = welcome.getByRole('button', { name: `New ${kind}` });
    const line = welcome.getByText(message).closest('p');
    expect(line).toBeInTheDocument();

    rerender(<GatewayWelcome kind={kind} loading={false} onCreate={onCreate} />);
    expect(line).toBeInTheDocument();
    expect(welcome.queryByText(message)).not.toBeInTheDocument();
    expect(line?.querySelector('br')).toHaveAttribute('aria-hidden', 'true');
    expect(welcome.getByRole('button', { name: `New ${kind}` })).toBe(create);
    fireEvent.click(create);
    expect(onCreate).toHaveBeenCalledOnce();

    rerender(<GatewayWelcome kind={kind} loading onCreate={onCreate} />);
    const pending = welcome.getByText(message);
    expect(pending).toBeVisible();
    expect(pending.closest('p')).toBe(line);
  },
);

it('omits the status line when the Consumer welcome has no loading prop', () => {
  render(<GatewayWelcome kind="consumer" />);
  const heading = screen.getByRole('heading', { name: 'An agent for every event' });
  expect(heading.closest('header')?.querySelector('p')).toBeNull();
});
