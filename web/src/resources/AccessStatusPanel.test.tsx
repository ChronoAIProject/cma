import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { AccessStatusPanel } from './AccessStatusPanel';
import { ScopedNavigation } from './ScopedNavigation';
import { ApiError, createClient } from '@cma/client';
import { renderWithQueryClient } from '../test/query';
import { useNavigationScope } from './NavigationScope';

const choices = {
  options: [
    { value: '', label: 'Personal' },
    { value: 'shared', label: 'Shared' },
  ],
  unavailable: true,
};

it('keeps the selected scope visible and disables repeated retry while the existing read is pending', () => {
  const reload = vi.fn();
  const close = vi.fn();
  const { rerender } = render(
    <AccessStatusPanel choices={{ ...choices, reload }} scope="shared" onClose={close} />,
  );
  expect(screen.getByRole('heading', { name: 'Shared' })).toBeVisible();
  expect(screen.getByRole('alert')).toHaveTextContent('Your organizations didn’t load');
  const retry = screen.getByRole('button', { name: 'Try again' });
  retry.focus();
  fireEvent.click(retry);
  expect(reload).toHaveBeenCalledOnce();
  rerender(
    <AccessStatusPanel
      choices={{ ...choices, reload, loading: true }}
      scope="shared"
      onClose={close}
    />,
  );
  expect(retry).toHaveAttribute('aria-disabled', 'true');
  expect(retry).toHaveFocus();
  fireEvent.click(retry);
  expect(reload).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole('button', { name: 'Back to your current view' }));
  expect(close).toHaveBeenCalledOnce();
});

it('opens locally and returns focus without navigating or losing the current draft', async () => {
  const navigate = vi.fn();
  render(
    <ScopedNavigation
      client={createClient({ fetch: vi.fn() })}
      personal={<textarea aria-label="Current draft" defaultValue="Retain my draft" />}
      scope=""
      choices={choices}
      onNavigate={navigate}
    />,
  );
  const trigger = screen.getByRole('button', { name: 'Review access' });
  trigger.focus();
  fireEvent.click(trigger);
  expect(screen.getByRole('dialog', { name: 'Access' })).toBeVisible();
  fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByLabelText('Current draft')).toHaveValue('Retain my draft');
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(navigate).not.toHaveBeenCalled();
});

it('returns focus to access after retry restores organization choices', async () => {
  const client = createClient({ fetch: vi.fn() });
  const navigate = vi.fn();
  const view = (unavailable: boolean) => (
    <ScopedNavigation
      client={client}
      personal={<textarea aria-label="Current draft" defaultValue="Retain my draft" />}
      scope=""
      choices={{ ...choices, unavailable }}
      onNavigate={navigate}
    />
  );
  const { rerender } = render(view(true));
  const trigger = screen.getByRole('button', { name: 'Review access' });
  trigger.focus();
  fireEvent.click(trigger);
  rerender(view(false));
  expect(screen.getByRole('status')).toHaveTextContent('Organization choices are available');
  fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
  await waitFor(() => expect(trigger).toHaveFocus());
  expect(screen.getByLabelText('Current draft')).toHaveValue('Retain my draft');
  expect(navigate).not.toHaveBeenCalled();
});

it.each(['success', 'another error'] as const)(
  'keeps the real organization retry focused and guarded until %s',
  async (outcome) => {
    const fetch = vi.fn();
    const client = createClient({ fetch });
    type Organizations = Awaited<ReturnType<typeof client.resourceAccess.organizations>>;
    let settle!: (result: Organizations | ApiError) => void;
    const pending = new Promise<Organizations>((resolve, reject) => {
      settle = (result) => (result instanceof ApiError ? reject(result) : resolve(result));
    });
    const unavailable = new ApiError(503, 'Temporarily unavailable');
    const organizations = vi
      .spyOn(client.resourceAccess, 'organizations')
      .mockRejectedValueOnce(unavailable)
      .mockReturnValueOnce(pending);
    const navigate = vi.fn();
    const user = userEvent.setup();

    function Navigation() {
      const observed = useNavigationScope(client, '');
      return (
        <ScopedNavigation
          client={client}
          personal={<textarea aria-label="Current draft" defaultValue="Retain my draft" />}
          scope=""
          choices={observed}
          onNavigate={navigate}
        />
      );
    }

    renderWithQueryClient(<Navigation />);
    const trigger = await screen.findByRole('button', { name: 'Review access' });
    await user.click(trigger);
    await screen.findByText('Your organizations didn’t load');
    expect(screen.getByRole('heading', { name: 'Personal' })).toBeVisible();

    const retry = screen.getByRole('button', { name: 'Try again' });
    await user.click(retry);
    await waitFor(() => expect(organizations).toHaveBeenCalledTimes(2));
    expect(retry).toHaveAttribute('aria-disabled', 'true');
    expect(retry).toHaveFocus();
    await user.click(retry);
    await user.keyboard('{Enter}');
    expect(organizations).toHaveBeenCalledTimes(2);
    expect(retry).toHaveFocus();

    await act(async () => settle(outcome === 'success' ? { items: [] } : unavailable));
    await screen.findByText(
      outcome === 'success'
        ? 'Organization choices are available'
        : 'Your organizations didn’t load',
    );
    expect(screen.getByRole('button', { name: 'Try again' })).toBe(retry);
    expect(retry).not.toHaveAttribute('aria-disabled');
    expect(retry).toHaveFocus();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(trigger).toHaveFocus());
    expect(screen.getByLabelText('Current draft')).toHaveValue('Retain my draft');
    expect(navigate).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  },
);
