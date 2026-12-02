import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { QueryIdentity } from '../data/queryIdentity';
import { needsNavigationConfirmation, requestNavigation } from '../routing/navigationGuard';
import { renderWithQueryClient as render } from '../test/query';
import { PlatformSettings } from './PlatformSettings';
import { openSettingsEditors } from './settingsTestSupport';
import { operatorClient } from './testFixtures';

const destination = { url: '/docs', state: null };

function warnsOnReload() {
  const event = new Event('beforeunload', { cancelable: true });
  return !window.dispatchEvent(event);
}

it('protects Settings edits until save succeeds', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const field = screen.getByLabelText('Agent log retention (days)', { selector: 'input' });
  fireEvent.change(field, { target: { value: '45' } });

  expect(warnsOnReload()).toBe(true);
  const proceed = vi.fn();
  act(() => requestNavigation(destination, proceed));
  await user.click(await screen.findByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  expect(field).toHaveValue(45);

  await user.click(screen.getByRole('button', { name: 'Save settings' }));
  await waitFor(() => expect(screen.getByText(/Settings saved at revision/)).toBeVisible());
  expect(needsNavigationConfirmation(destination)).toBe(false);
  expect(warnsOnReload()).toBe(false);
});

it('protects an unconfirmed clean write until explicit discard', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  client.admin.replaceSettings.mockRejectedValue(new Error('Disconnected'));
  render(<PlatformSettings client={client} />);
  await user.click(await screen.findByRole('button', { name: 'Save settings' }));
  await screen.findByText(/Your draft is retained/);
  expect(warnsOnReload()).toBe(true);

  const proceed = vi.fn();
  act(() => requestNavigation(destination, proceed));
  await user.click(await screen.findByRole('button', { name: 'Leave without saving' }));
  expect(proceed).toHaveBeenCalledOnce();
  expect(needsNavigationConfirmation(destination)).toBe(false);
  expect(warnsOnReload()).toBe(false);
});

it('keeps navigation protection while the same session is being verified', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  const editor = (ready: boolean) => (
    <QueryIdentity value={{ epoch: 0, ready, canRead: () => ready }}>
      <PlatformSettings client={client} />
    </QueryIdentity>
  );
  const { rerender } = render(editor(true));
  await openSettingsEditors();
  const retentionLabel = 'Agent log retention (days)';
  const field = screen.getByLabelText(retentionLabel, { selector: 'input' });
  fireEvent.change(field, { target: { value: '45' } });

  rerender(editor(false));
  expect(screen.queryByLabelText(retentionLabel, { selector: 'input' })).toBeNull();
  expect(warnsOnReload()).toBe(true);
  const proceed = vi.fn();
  act(() => requestNavigation(destination, proceed));
  await user.click(await screen.findByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();

  rerender(editor(true));
  await openSettingsEditors();
  expect(screen.getByLabelText(retentionLabel, { selector: 'input' })).toHaveValue(45);
});
