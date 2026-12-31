import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { QueryIdentity } from '../data/queryIdentity';
import { needsNavigationConfirmation, requestNavigation } from '../routing/navigationGuard';
import { ServiceBody } from '../services/ServiceBody';
import { deferred } from '../data/testing/deferred.test-support';
import { renderPageWithQueryClient as render } from '../test/query';
import { PlatformSettings } from './PlatformSettings';
import { openSettingsEditors } from '../test/settingsTestSupport';
import { testBudget } from '../test/spendTestFixtures';
import { operatorClient, settings, stored } from './testFixtures';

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

it('pauses navigation warnings when leaving Platform Settings during a pending save', async () => {
  const user = userEvent.setup();
  const pending = deferred<typeof stored>();
  const client = operatorClient();
  client.admin.replaceSettings.mockReturnValue(pending.promise);
  const view = (visible: boolean) => (
    <ServiceBody visible={visible}>
      <PlatformSettings client={client} />
    </ServiceBody>
  );
  const { rerender } = render(view(true));
  await user.click(await screen.findByRole('button', { name: 'Save settings' }));
  expect(warnsOnReload()).toBe(true);

  await act(() => requestNavigation(destination, () => rerender(view(false))));
  await user.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(needsNavigationConfirmation({ url: '/event-gateway', state: null })).toBe(false);
  expect(warnsOnReload()).toBe(false);

  await act(() => pending.reject(new Error('Disconnected')));
  expect(needsNavigationConfirmation({ url: '/event-gateway', state: null })).toBe(false);
  expect(warnsOnReload()).toBe(false);

  rerender(view(true));
  expect(await screen.findByText(/Your draft is retained/)).toBeVisible();
  expect(needsNavigationConfirmation(destination)).toBe(true);
  expect(warnsOnReload()).toBe(true);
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

it.each([
  ['no other edits', false],
  ['a saved policy', true],
  ['another field edit', true],
  ['an unconfirmed save', true],
] as const)(
  'protects changes after removing the default policy with %s: %s',
  async (caseName, protectedAfterRemoval) => {
    const user = userEvent.setup();
    const client = operatorClient();
    const model_budget =
      caseName === 'a saved policy'
        ? { enabled: false, owners: [], default_policy: testBudget.default_policy }
        : { enabled: false, owners: [] };
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      settings: { ...settings, model_budget },
    });
    client.admin.replaceSettings.mockRejectedValue(new Error('Disconnected'));
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    expect(needsNavigationConfirmation(destination)).toBe(false);
    expect(warnsOnReload()).toBe(false);

    if (caseName === 'an unconfirmed save') {
      await user.click(screen.getByRole('button', { name: 'Save settings' }));
      await screen.findByText(/Your draft is retained/);
    }
    if (caseName !== 'a saved policy') {
      await user.click(screen.getByRole('button', { name: 'Configure default owner policy' }));
      expect(needsNavigationConfirmation(destination)).toBe(true);
      expect(warnsOnReload()).toBe(true);
    }
    if (caseName === 'another field edit') {
      fireEvent.change(screen.getByLabelText('Agent log retention (days)', { selector: 'input' }), {
        target: { value: '45' },
      });
    }

    await user.click(screen.getByRole('button', { name: 'Remove default owner policy' }));
    expect(screen.getByRole('button', { name: 'Configure default owner policy' })).toBeVisible();
    expect(needsNavigationConfirmation(destination)).toBe(protectedAfterRemoval);
    expect(warnsOnReload()).toBe(protectedAfterRemoval);
    expect(client.admin.replaceSettings).toHaveBeenCalledTimes(
      caseName === 'an unconfirmed save' ? 1 : 0,
    );
  },
);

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

it('shows only the spend status panel for its item', async () => {
  render(
    <PlatformSettings
      client={operatorClient()}
      section="service-configuration"
      item="spend-status"
    />,
  );
  expect(await screen.findByRole('heading', { name: 'Platform spend status' })).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Service Configuration and Spend' })).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Spend controls', hidden: true })).not.toBeVisible();
  expect(screen.queryByRole('heading', { level: 3 })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save settings' })).toBeNull();
  expect(screen.queryByText('Revision 4')).toBeNull();
});

it('names a hidden item of the section whose numeric field blocks saving', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  const view = (item: 'sandboxes_per_user' | 'visitor_launches') => (
    <PlatformSettings client={client} section="sandbox-limits" item={item} />
  );
  const { rerender } = render(view('sandboxes_per_user'));
  await user.click(await screen.findByRole('button', { name: 'Edit Sandboxes per user' }));
  fireEvent.change(screen.getByLabelText('Sandboxes per user', { selector: 'input' }), {
    target: { value: '70000' },
  });
  expect(screen.queryByText(/Correct the numeric fields/)).toBeNull();

  rerender(view('visitor_launches'));
  expect(
    screen.getByText('Correct the numeric fields in Sandboxes per user before saving.'),
  ).toBeVisible();
  expect(screen.getByRole('button', { name: 'Save settings' })).toBeDisabled();
});
