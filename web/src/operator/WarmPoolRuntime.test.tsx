import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { WarmPools } from './WarmPools';
import { WarmPoolRuntime } from './WarmPoolRuntime';
import { operatorClient, warmPool } from './testFixtures';

const desktopImage = `registry.example/cma-runtime-omarchy@sha256:${'b'.repeat(64)}`;
const previousDesktopImage = `registry.example/cma-runtime-omarchy@sha256:${'c'.repeat(64)}`;

function renderPools(available: boolean, target: number, observed = true, claimable = true) {
  const client = operatorClient();
  const standard = { ...warmPool, id: 'standard', current_runtime: true };
  const desktop = {
    ...standard,
    id: 'desktop',
    image: desktopImage,
    config_sha256: 'b'.repeat(64),
    machine: true,
    target_replicas: target,
    ready_replicas: 0,
    observed,
  };
  client.admin.listWarmPools.mockResolvedValue({
    items: [
      standard,
      {
        ...standard,
        id: 'large',
        cpu_millis: 2000,
        config_sha256: 'e'.repeat(64),
      },
      { ...standard, id: 'old-standard', current_runtime: false, config_sha256: 'd'.repeat(64) },
      desktop,
      { ...desktop, id: 'old-desktop', current_runtime: false, image: previousDesktopImage },
    ],
    default_cpu_millis: standard.cpu_millis,
    default_memory_mib: standard.memory_mib,
    default_image: standard.image,
    default_config_sha256: standard.config_sha256,
    default_claim_pool_id: available ? standard.id : null,
    default_capacity_pool_id: available ? standard.id : null,
    machine_image: desktop.image,
    machine_config_sha256: desktop.config_sha256,
    machine_claim_pool_id: available && claimable ? desktop.id : null,
    machine_capacity_pool_id: available ? desktop.id : null,
    runtime_versions: [
      { image: standard.image, version: '1.2.3' },
      { image: desktop.image, version: '2.3.4' },
      { image: previousDesktopImage, version: '2.3.3' },
    ],
    available,
  });
  render(<WarmPools client={client} />);
}

describe('warm pool runtime sections', () => {
  it('keeps history and default claim authority with each runtime', async () => {
    const user = userEvent.setup();
    renderPools(true, 3);
    const standard = within(await screen.findByRole('region', { name: 'Standard runtime' }));
    const desktop = within(screen.getByRole('region', { name: 'Shared desktop runtime' }));

    expect(standard.getAllByText('cma-runtime · 1.2.3')).toHaveLength(2);
    expect(desktop.getByText('cma-runtime-omarchy · 2.3.4')).toBeVisible();
    expect(desktop.getByText(desktopImage)).not.toBeVisible();
    await user.click(desktop.getByText('cma-runtime-omarchy · 2.3.4'));
    expect(desktop.getByText(desktopImage)).toBeVisible();

    expect(standard.getAllByText('Used for new default-size Agents')).toHaveLength(1);
    expect(desktop.getAllByText('Used for new default-size Agents')).toHaveLength(1);
    expect(standard.getByText('For matching size')).toBeVisible();
    expect(standard.queryByText('No ready spare')).toBeNull();
    expect(desktop.getByText('No ready spare')).toBeVisible();

    const oldStandard = within(
      standard.getByRole('table', { name: 'Standard runtime previous pools' }),
    );
    const oldDesktop = within(
      desktop.getByRole('table', { name: 'Shared desktop runtime previous pools' }),
    );
    expect(oldStandard.getByText('cma-runtime · 1.2.3')).toBeVisible();
    expect(oldDesktop.getByText('cma-runtime-omarchy · 2.3.3')).toBeVisible();
    expect(oldStandard.queryByRole('button', { name: /^Update target/ })).toBeNull();
    expect(oldDesktop.queryByRole('button', { name: /^Update target/ })).toBeNull();
  });

  it('keeps default readiness unknown on an older response with a matching configuration', async () => {
    const client = operatorClient();
    client.admin.listWarmPools.mockResolvedValue({
      items: [{ ...warmPool, observed: true, ready_replicas: 0 }],
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_image: warmPool.image,
      default_config_sha256: warmPool.config_sha256,
      available: true,
    });
    render(<WarmPools client={client} />);
    const standard = within(await screen.findByRole('region', { name: 'Standard runtime' }));
    expect(standard.getByText('Default configuration')).toBeVisible();
    expect(standard.getByText('Ready capacity unknown for new default-size Agents.')).toBeVisible();
    expect(standard.queryByText('Used for new default-size Agents')).toBeNull();
    expect(standard.queryByText('No ready spare')).toBeNull();
  });

  it('warns about confirmed zero when the legacy allocator skips the default pool', async () => {
    renderPools(true, 3, true, false);
    const desktop = within(await screen.findByRole('region', { name: 'Shared desktop runtime' }));
    expect(desktop.getByText('No ready spare')).toBeVisible();
    expect(desktop.queryByText('Used for new default-size Agents')).toBeNull();
  });

  it.each([
    [true, 0, true, 'Spare capacity disabled'],
    [true, 3, false, 'Ready capacity unknown'],
    [false, 3, true, 'Ready capacity unknown'],
  ])(
    'distinguishes disabled and unknown capacity (%s, %s, %s)',
    async (available, target, observed, text) => {
      renderPools(available, target, observed);
      const desktop = within(await screen.findByRole('region', { name: 'Shared desktop runtime' }));
      expect(desktop.getByText(new RegExp(text))).toBeVisible();
      expect(desktop.queryByText('No ready spare')).toBeNull();
    },
  );

  it('gives each runtime history landmark and table a unique, runtime-qualified accessible name', async () => {
    renderPools(true, 3);
    const standardSection = await screen.findByRole('region', { name: 'Standard runtime' });
    const desktopSection = screen.getByRole('region', { name: 'Shared desktop runtime' });

    expect(
      within(standardSection).getByRole('heading', { level: 3, name: 'Standard runtime' }),
    ).toBeVisible();
    expect(
      within(desktopSection).getByRole('heading', { level: 3, name: 'Shared desktop runtime' }),
    ).toBeVisible();

    const expectedRegions = [
      'Warm pools',
      'Standard runtime',
      'Current runtime pools',
      'Standard runtime previous pools',
      'Shared desktop runtime',
      'Shared desktop pool',
      'Shared desktop runtime previous pools',
    ];
    const regions = screen.getAllByRole('region');
    expect(regions).toHaveLength(expectedRegions.length);
    expectedRegions.forEach((name, index) => {
      expect(regions[index]).toHaveAccessibleName(name);
      expect(regions[index]).toBeVisible();
      expect(screen.getAllByRole('region', { name })).toHaveLength(1);
    });

    const expectedTables = [
      'Current runtime pools',
      'Standard runtime previous pools',
      'Shared desktop pool',
      'Shared desktop runtime previous pools',
    ];
    const tables = screen.getAllByRole('table');
    expect(tables).toHaveLength(expectedTables.length);
    expectedTables.forEach((name, index) => {
      expect(tables[index]).toHaveAccessibleName(name);
      expect(tables[index]).toBeVisible();
      expect(screen.getAllByRole('table', { name })).toHaveLength(1);
    });

    expect(screen.queryByRole('region', { name: 'Previous runtime pools' })).toBeNull();
    expect(screen.queryByRole('table', { name: 'Previous runtime pools' })).toBeNull();

    const standardHistory = screen.getByRole('region', { name: 'Standard runtime previous pools' });
    const desktopHistory = screen.getByRole('region', {
      name: 'Shared desktop runtime previous pools',
    });
    expect(standardSection).toContainElement(standardHistory);
    expect(desktopSection).toContainElement(desktopHistory);
    expect(
      within(standardHistory).getByRole('table', { name: 'Standard runtime previous pools' }),
    ).toBeVisible();
    expect(
      within(desktopHistory).getByRole('table', { name: 'Shared desktop runtime previous pools' }),
    ).toBeVisible();
  });

  it('keeps collapsed previous-pool histories distinct when both runtimes are expanded', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const retired = {
      ...warmPool,
      target_replicas: 0,
      ready_replicas: 0,
      provider_target_replicas: 0,
      status: 'disabled' as const,
      observed: true,
      error: null,
      current_runtime: false,
    };
    client.admin.listWarmPools.mockResolvedValue({
      items: [
        { ...warmPool, id: 'standard', current_runtime: true },
        { ...retired, id: 'old-standard', config_sha256: 'd'.repeat(64) },
        {
          ...warmPool,
          id: 'desktop',
          image: desktopImage,
          config_sha256: 'b'.repeat(64),
          machine: true,
          current_runtime: true,
        },
        {
          ...retired,
          id: 'old-desktop',
          image: previousDesktopImage,
          config_sha256: 'c'.repeat(64),
          machine: true,
        },
      ],
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_image: warmPool.image,
      default_config_sha256: warmPool.config_sha256,
      machine_image: desktopImage,
      machine_config_sha256: 'b'.repeat(64),
      available: true,
    });

    render(<WarmPools client={client} />);
    const standardSection = await screen.findByRole('region', { name: 'Standard runtime' });
    const desktopSection = screen.getByRole('region', { name: 'Shared desktop runtime' });

    expect(
      screen.getByRole('table', { name: 'Standard runtime retained previous templates' }),
    ).not.toBeVisible();
    expect(
      screen.getByRole('table', { name: 'Shared desktop runtime retained previous templates' }),
    ).not.toBeVisible();

    await user.click(within(standardSection).getByText('Retained previous templates (1)'));
    await user.click(within(desktopSection).getByText('Retained previous templates (1)'));

    for (const name of [
      'Standard runtime retained previous templates',
      'Shared desktop runtime retained previous templates',
    ]) {
      expect(screen.getAllByRole('region', { name })).toHaveLength(1);
      expect(screen.getByRole('region', { name })).toBeVisible();
      expect(screen.getAllByRole('table', { name })).toHaveLength(1);
      expect(screen.getByRole('table', { name })).toBeVisible();
    }
    expect(screen.queryByRole('region', { name: 'Previous runtime pools' })).toBeNull();
    expect(screen.queryByRole('table', { name: 'Previous runtime pools' })).toBeNull();
  });

  it('derives previous-pool region and table names from the runtime section title', () => {
    const client = operatorClient();
    render(
      <WarmPoolRuntime
        title="Custom runtime"
        currentLabel="Custom runtime pools"
        image={warmPool.image}
        configSha={warmPool.config_sha256}
        claimPoolId={null}
        capacityPoolId={null}
        available
        pools={[{ ...warmPool, id: 'old-custom', current_runtime: false }]}
        empty="No custom runtime pools."
        versions={undefined}
        client={client}
        onChanged={() => {}}
      />,
    );

    expect(screen.getByRole('heading', { level: 3, name: 'Custom runtime' })).toBeVisible();
    expect(screen.getByRole('region', { name: 'Custom runtime' })).toBeVisible();
    expect(screen.getByRole('region', { name: 'Custom runtime previous pools' })).toBeVisible();
    expect(screen.getByRole('table', { name: 'Custom runtime previous pools' })).toBeVisible();
    expect(screen.queryByRole('region', { name: 'Previous runtime pools' })).toBeNull();
    expect(screen.queryByRole('table', { name: 'Previous runtime pools' })).toBeNull();
  });
});
