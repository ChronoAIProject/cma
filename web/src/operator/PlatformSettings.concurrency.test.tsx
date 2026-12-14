import { fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { renderWithQueryClient as render } from '../test/query';
import { PlatformSettings } from './PlatformSettings';
import { Operations } from './Operations';
import { operatorClient, stored } from './testFixtures';

const label = 'Ordinary relay requests per Agent Manager';
const capacity = {
  streams: { ordinary: 125, reserved: 0 },
  requests: { ordinary: 46, reserved: 2 },
  connections: { ordinary: 11, reserved: 5 },
};

it('shows the reported startup limit and saves an explicit override at the current revision', async () => {
  const client = operatorClient();
  const settings = {
    ...stored.settings,
    concurrency: { ordinary_relay_requests: null, file_preview_concurrency: 6 },
  };
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings,
    runtime_capacity: { ...capacity, unpooled_requests: { ordinary: 40, reserved: 8 } },
    concurrency_defaults: { ordinary_relay_requests: 137 },
  });
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: label });
  const runtime = within(screen.getByRole('region', { name: 'Runtime capacity' }));
  expect(runtime.getByText('125 ordinary, 0 reserved')).toBeVisible();
  expect(runtime.getByText('46 ordinary, 2 reserved')).toBeVisible();
  expect(runtime.getByText('11 ordinary, 5 reserved')).toBeVisible();
  expect(runtime.getByText(/40 ordinary and 8 reserved slots/)).toBeVisible();
  expect(runtime.queryByRole('button')).toBeNull();
  expect(within(card).getByText('137 (startup default)')).toBeVisible();
  await userEvent.click(within(card).getByRole('button', { name: 'Edit ' + label }));
  const inherit = within(card).getByRole('checkbox', { name: 'Use startup default' });
  expect(inherit).toBeChecked();
  await userEvent.click(inherit);
  const input = within(card).getByRole('spinbutton', { name: label });
  expect(input).toHaveValue(137);
  const save = screen.getByRole('button', { name: 'Save settings' });
  for (const invalid of ['0', '4097', '1.5', '']) {
    fireEvent.change(input, { target: { value: invalid } });
    expect(save).toBeDisabled();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
  }
  fireEvent.change(input, { target: { value: '137' } });
  await userEvent.click(save);
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: stored.revision,
      settings: {
        ...settings,
        concurrency: { ordinary_relay_requests: 137, file_preview_concurrency: 6 },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('restores inheritance while retaining other concurrency fields on the revisioned write', async () => {
  const client = operatorClient();
  const concurrency = {
    ordinary_relay_requests: 37,
    file_preview_concurrency: null,
    future_limit: 19,
  };
  const settings = { ...stored.settings, concurrency };
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings,
    concurrency_defaults: { ordinary_relay_requests: 51 },
  });
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: label });
  await userEvent.click(within(card).getByRole('button', { name: 'Edit ' + label }));
  const inherit = within(card).getByRole('checkbox', { name: 'Use startup default' });
  expect(inherit).not.toBeChecked();
  await userEvent.click(inherit);
  await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: stored.revision,
      settings: { ...settings, concurrency: { ...concurrency, ordinary_relay_requests: null } },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('saves an unrelated edit on older backends without introducing a concurrency group', async () => {
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: 'Sandboxes per user' });
  expect(screen.queryByRole('region', { name: 'Runtime capacity' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Edit ' + label })).toBeNull();
  await userEvent.click(within(card).getByRole('button', { name: 'Edit Sandboxes per user' }));
  fireEvent.change(within(card).getByRole('spinbutton'), { target: { value: '7' } });
  await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: stored.revision,
      settings: {
        ...stored.settings,
        limits: { ...stored.settings.limits, max_sandboxes_per_user: 7 },
      },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('keeps an edited override out of a replacement when a newer backend response omits the field', async () => {
  const client = operatorClient();
  const current = { ...stored, revision: stored.revision + 1 };
  client.admin.readSettings
    .mockResolvedValueOnce({
      ...stored,
      settings: {
        ...stored.settings,
        concurrency: { ordinary_relay_requests: 4, file_preview_concurrency: 6 },
      },
      concurrency_defaults: { ordinary_relay_requests: 30 },
    })
    .mockResolvedValue(current);
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: label });
  await userEvent.click(within(card).getByRole('button', { name: 'Edit ' + label }));
  fireEvent.change(within(card).getByRole('spinbutton'), { target: { value: '7' } });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  expect(await screen.findByRole('button', { name: 'Review retained draft' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Load current values' }));
  expect(screen.queryByRole('button', { name: 'Edit ' + label })).toBeNull();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('edits only the advertised small file preview limit and preserves the relay override', async () => {
  const client = operatorClient();
  const previewLabel = 'Small file previews per Agent Manager';
  const concurrency = { ordinary_relay_requests: 75, file_preview_concurrency: null };
  const settings = { ...stored.settings, concurrency };
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings,
    concurrency_defaults: { ordinary_relay_requests: 137, file_preview_concurrency: 8 },
  });
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: previewLabel });
  expect(
    within(card).getByText('Limits how many small files each Agent Manager can preview at once.'),
  ).toBeVisible();
  expect(within(card).getByText('8 (startup default)')).toBeVisible();
  await userEvent.click(within(card).getByRole('button', { name: 'Edit ' + previewLabel }));
  await userEvent.click(within(card).getByRole('checkbox', { name: 'Use startup default' }));
  const input = within(card).getByRole('spinbutton', { name: previewLabel });
  const save = screen.getByRole('button', { name: 'Save settings' });
  fireEvent.change(input, { target: { value: '9' } });
  expect(save).toBeDisabled();
  fireEvent.change(input, { target: { value: '1' } });
  await userEvent.click(save);
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: stored.revision,
      settings: { ...settings, concurrency: { ...concurrency, file_preview_concurrency: 1 } },
    },
    { signal: expect.any(AbortSignal) },
  );
});

it('offers the two supported concurrency controls in operator navigation after one settings read', async () => {
  const client = operatorClient();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: {
      ...stored.settings,
      concurrency: { ordinary_relay_requests: 39, file_preview_concurrency: 2 },
    },
    concurrency_defaults: { ordinary_relay_requests: 87, file_preview_concurrency: 8 },
    runtime_capacity: capacity,
  });
  window.history.replaceState(null, '', '/operations?tab=settings&section=service-configuration');
  render(<Operations client={client} capabilities={['configure_platform']} />);
  const nav = screen.getByRole('navigation', { name: 'Platform settings sections' });
  const link = await within(nav).findByRole('link', {
    name: 'Small File Previews per Agent Manager',
  });
  expect(
    within(nav).getByRole('link', { name: 'Ordinary Relay Requests per Agent Manager' }),
  ).toBeVisible();
  const runtime = await screen.findByRole('region', { name: 'Runtime capacity' });
  expect(within(runtime).queryByText(/outside the connection pool/)).toBeNull();
  await userEvent.click(link);
  expect(
    within(
      await screen.findByRole('region', { name: 'Small file previews per Agent Manager' }),
    ).getByText('2'),
  ).toBeVisible();
  expect(client.admin.readSettings).toHaveBeenCalledTimes(1);
});

it('keeps the read-only capacity overview out of a single-setting editor', async () => {
  const client = operatorClient();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    settings: {
      ...stored.settings,
      concurrency: { ordinary_relay_requests: 90, file_preview_concurrency: 4 },
    },
    runtime_capacity: capacity,
  });
  render(
    <PlatformSettings
      client={client}
      section="service-configuration"
      item="ordinary_relay_requests"
    />,
  );
  await screen.findByRole('region', { name: label });
  expect(screen.queryByRole('region', { name: 'Runtime capacity' })).toBeNull();
});

it('updates the settings navigation when an explicit refresh begins serving the concurrency fields', async () => {
  const client = operatorClient();
  client.admin.readSettings.mockResolvedValueOnce(stored).mockResolvedValue({
    ...stored,
    revision: stored.revision + 1,
    settings: {
      ...stored.settings,
      concurrency: { ordinary_relay_requests: null, file_preview_concurrency: null },
    },
    concurrency_defaults: { ordinary_relay_requests: 35, file_preview_concurrency: 8 },
  });
  window.history.replaceState(null, '', '/operations?tab=settings&section=service-configuration');
  render(<Operations client={client} capabilities={['configure_platform']} />);
  const nav = screen.getByRole('navigation', { name: 'Platform settings sections' });
  const refresh = await screen.findByRole('button', { name: 'Refresh settings availability' });
  expect(
    within(nav).queryByRole('link', { name: 'Small File Previews per Agent Manager' }),
  ).toBeNull();
  await userEvent.click(refresh);
  const link = await within(nav).findByRole('link', {
    name: 'Small File Previews per Agent Manager',
  });
  await userEvent.click(link);
  expect(
    within(
      await screen.findByRole('region', { name: 'Small file previews per Agent Manager' }),
    ).getByText('8 (startup default)'),
  ).toBeVisible();
  expect(client.admin.readSettings).toHaveBeenCalledTimes(2);
});
