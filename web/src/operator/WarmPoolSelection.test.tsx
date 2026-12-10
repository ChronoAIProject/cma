import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { renderWithQueryClient as render } from '../test/query';
import { WarmPools } from './WarmPools';
import { operatorClient, warmPool } from './testFixtures';

const selected = { ...warmPool, id: 'resized', cpu_millis: 2000, ready_replicas: 0 };
const disabled = {
  ...warmPool,
  target_replicas: 0,
  ready_replicas: 0,
  status: 'disabled' as const,
};
const desktop = { ...warmPool, id: 'desktop', machine: true, image: 'desktop-image' };
const inventory = {
  items: [disabled, selected, desktop],
  available: true,
  default_image: warmPool.image,
  default_cpu_millis: 1000,
  default_memory_mib: 4096,
  default_claim_pool_id: null,
  default_selectable_pool_id: selected.id,
  machine_image: desktop.image,
  machine_selectable_pool_id: desktop.id,
};

it('shows the selected pool at its real size even with no claimable spare', async () => {
  const client = operatorClient();
  client.admin.listWarmPools.mockResolvedValue(inventory);
  render(<WarmPools client={client} />);

  const standard = within(await screen.findByRole('region', { name: 'Standard runtime' }));
  const table = within(standard.getByRole('table', { name: 'Current runtime pools' }));
  expect(table.getAllByRole('row', { name: /Warm pool/ })).toHaveLength(1);
  expect(table.getByRole('row', { name: /2000 millicores/ })).toHaveTextContent('Default pool');
  expect(table.getByRole('spinbutton', { name: /^Ready Sandbox target/ })).toBeEnabled();
  expect(standard.getByText('New Agents use 2000 millicores / 4096 MiB.')).toBeVisible();
  expect(standard.getByText('No ready spare')).toBeVisible();
  expect(screen.getByText('Configure a warm pool')).toBeVisible();
});

it('offers each known runtime independently and hides create when the inventory is unavailable', async () => {
  const client = operatorClient();
  const older = {
    items: inventory.items,
    available: true,
    default_image: warmPool.image,
    default_cpu_millis: 1000,
    default_memory_mib: 4096,
    machine_image: desktop.image,
    machine_selectable_pool_id: desktop.id,
  };
  client.admin.listWarmPools.mockResolvedValue(older);
  render(<WarmPools client={client} />);
  await screen.findByText('Active pool unknown.');
  await userEvent.click(screen.getByText('Configure a warm pool'));
  await userEvent.click(screen.getByRole('button', {name: /Runtime/i}));
  expect(screen.queryByRole('option', {name:'Standard runtime'})).toBeNull();
  expect(screen.getByRole('option', {name:'Shared desktop runtime'})).toBeVisible();
  await userEvent.keyboard('{Escape}');

  client.admin.listWarmPools.mockResolvedValue({
    ...inventory,
    available: false,
    default_selectable_pool_id: null,
  });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh pools' }));
  await screen.findByText(/Warm pool capacity is currently unavailable/);
  expect(screen.queryByText('Configure a warm pool')).toBeNull();
});

it('names the enabled pool before replacing it and shows the actual disable receipt alongside history', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  const created = { ...selected, id: 'larger', cpu_millis: 3000, target_replicas: 2 };
  const receipt = { ...created, disabled_pool: {
    id: selected.id, cpu_millis: selected.cpu_millis, memory_mib: selected.memory_mib,
    target_replicas: selected.target_replicas, ready_replicas: 1,
  } };
  client.admin.listWarmPools.mockResolvedValueOnce(inventory).mockResolvedValue({
    ...inventory, items: [{ ...selected, target_replicas: 0, status: 'disabled' }, created, desktop],
    default_selectable_pool_id: created.id,
  });
  client.admin.configureWarmPool.mockResolvedValue(receipt);
  render(<WarmPools client={client} />);
  await user.click(await screen.findByText('Configure a warm pool'));
  const cpu = screen.getByLabelText('CPU (millicores)');
  fireEvent.change(cpu, {target:{value:'3000'}});
  const form = within(cpu.closest('form')!);
  const confirm = form.getByRole('button', {name:/Create pool and disable resized/});
  expect(form.getByText(/2000 millicores \/ 4096 MiB.*target 3.*Ready 0/i)).toBeVisible();
  expect(client.admin.configureWarmPool).not.toHaveBeenCalled();
  await user.click(confirm);
  expect(client.admin.configureWarmPool).toHaveBeenCalledWith(
    {runtime:'standard',cpu_millis:3000,memory_mib:4096,target_replicas:2},
    {idempotencyKey:expect.any(String)});
  expect(await screen.findByText('New Agents use 3000 millicores / 4096 MiB.')).toBeVisible();
  const standard = within(screen.getByRole('region', {name:'Standard runtime'}));
  expect(standard.getByText(/Disabled resized.*2000 millicores \/ 4096 MiB.*target 3.*Ready 1/i)).toBeVisible();
  expect(standard.getByRole('table', {name:'Standard runtime previous pools'})).toHaveTextContent('Disabled');
  expect(client.admin.resizeWarmPool).not.toHaveBeenCalled();
});

it('selects the runtime on Create when both slots are empty and reads the new default', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  const empty = {
    ...inventory,
    items: [disabled],
    default_selectable_pool_id: null,
    machine_selectable_pool_id: null,
  };
  const created = { ...desktop, id: 'new-desktop', cpu_millis: 3000, memory_mib: 8192 };
  client.admin.listWarmPools.mockResolvedValueOnce(empty).mockResolvedValue({
    ...empty,
    items: [disabled, created],
    machine_selectable_pool_id: created.id,
  });
  client.admin.configureWarmPool.mockResolvedValue(created);
  render(<WarmPools client={client} />);
  await user.click(await screen.findByText('Configure a warm pool'));
  const create = screen.getByRole('button', { name: 'Save pool target' }).closest('form')!;
  await user.click(within(create).getByRole('button', { name: /Runtime/i }));
  await user.click(screen.getByRole('option', { name: 'Shared desktop runtime' }));
  const form = within(screen.getByRole('button', { name: 'Save pool target' }).closest('form')!);
  fireEvent.change(form.getByLabelText('CPU (millicores)'), { target: { value: '3000' } });
  fireEvent.change(form.getByLabelText('Memory (MiB)'), { target: { value: '8192' } });
  await user.click(form.getByRole('button', { name: 'Save pool target' }));
  expect(client.admin.configureWarmPool).toHaveBeenCalledWith(
    { runtime: 'machine', cpu_millis: 3000, memory_mib: 8192, target_replicas: 2 },
    { idempotencyKey: expect.any(String) },
  );
  const machine = within(screen.getByRole('region', { name: 'Shared desktop runtime' }));
  expect(await machine.findByText('New Agents use 3000 millicores / 8192 MiB.')).toBeVisible();
  expect(machine.getByRole('spinbutton', { name: /^Ready Sandbox target/ })).toBeEnabled();
});

it('withdraws Create when refreshing a previously empty slot fails', async () => {
  const client = operatorClient();
  const empty = { ...inventory, items: [disabled, desktop], default_selectable_pool_id: null };
  client.admin.listWarmPools
    .mockResolvedValueOnce(empty)
    .mockRejectedValueOnce(new Error('offline'));
  render(<WarmPools client={client} />);
  expect(await screen.findByText('Configure a warm pool')).toBeVisible();
  await userEvent.click(screen.getByRole('button', { name: 'Refresh pools' }));
  await screen.findByText('Warm pools refresh failed.');
  expect(screen.queryByText('Configure a warm pool')).toBeNull();
  expect(client.admin.configureWarmPool).not.toHaveBeenCalled();
});
