import { act, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { AgentResources } from '@cma/client';
import { CmaClientProvider } from '../api/context';
import { testClient } from '../test/client';
import { WIRE_AGENT_RESOURCES as reading } from '../test/rest';
import { Resources, cpuMillis, formatBytes } from './Resources';
import type { SandboxResourceAvailability } from './sandboxInput';

const liveAvailability = { state: 'live', runtimeVersion: 'runtime-one' } as const;

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('cancels reads on pause, ignores late samples, and starts CPU measurement again on activation or image change', async () => {
  vi.useFakeTimers();
  let finish: (value: AgentResources) => void = () => {};
  const read = vi
    .fn()
    .mockResolvedValueOnce(reading)
    .mockImplementationOnce(
      () =>
        new Promise<AgentResources>((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce({ ...reading, uptime_ms: 20000, cpu_usage_usec: 11000000 })
    .mockResolvedValue({ ...reading, uptime_ms: 25000, cpu_usage_usec: 21000000 });
  const client = testClient({ readAgentResources: read });
  const draw = (availability: SandboxResourceAvailability) => (
    <CmaClientProvider client={client}>
      <Resources agentId="agt_1" sandboxId="sbx_1" availability={availability} release="0.14.2" />
    </CmaClientProvider>
  );
  const { rerender } = render(draw(liveAvailability));
  await act(async () => {});
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(read).toHaveBeenCalledTimes(2);
  rerender(
    draw({ state: 'paused', notice: 'Sandbox paused. Live resources resume when it is active.' }),
  );
  expect(read.mock.calls[1]?.[1].signal.aborted).toBe(true);
  await act(async () => finish({ ...reading, memory_bytes_used: 3 * 1024 ** 3 }));
  await act(() => vi.advanceTimersByTimeAsync(15000));
  expect(read).toHaveBeenCalledTimes(2);
  expect(screen.getAllByText('Paused', { selector: 'dd' })).toHaveLength(4);
  expect(screen.queryByText('0.14.2')).not.toBeInTheDocument();
  expect(screen.queryByRole('progressbar', { name: 'Memory' })).not.toBeInTheDocument();
  expect(screen.queryByRole('progressbar', { name: 'Context' })).not.toBeInTheDocument();
  rerender(draw(liveAvailability));
  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(3);
  expect(screen.getByText('0.14.2')).toBeVisible();
  expect(screen.getByText('measuring')).toBeInTheDocument();
  expect(screen.getByText('1 GiB / 8 GiB')).toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(screen.getByText('2 cores / 4 cores')).toBeInTheDocument();
  rerender(draw({ state: 'live', runtimeVersion: 'runtime-two' }));
  await act(async () => {});
  expect(read).toHaveBeenCalledTimes(5);
  expect(screen.getByText('measuring')).toBeInTheDocument();
});

it('computes CPU cores only from comparable monotonic Sandbox samples', () => {
  expect(cpuMillis(undefined, reading)).toBeUndefined();
  expect(cpuMillis(reading, { ...reading, uptime_ms: 15000, cpu_usage_usec: 11000000 })).toBe(2000);
  expect(cpuMillis(reading, { ...reading, uptime_ms: 9000 })).toBeUndefined();
  expect(cpuMillis(reading, { ...reading, uptime_ms: 15000, cpu_usage_usec: 5 })).toBeUndefined();
  expect(cpuMillis(reading, { ...reading, sandbox_id: 'other' })).toBeUndefined();
  expect(cpuMillis(reading, { ...reading, cpu_usage_usec: null })).toBeUndefined();
  expect(formatBytes(0)).toBe('0 B');
  expect(formatBytes(1536)).toBe('1.5 KiB');
});

it('renders the four Machine metrics and derives live CPU on the next read', async () => {
  vi.useFakeTimers();
  const read = vi
    .fn()
    .mockResolvedValueOnce(reading)
    .mockResolvedValue({ ...reading, uptime_ms: 15000, cpu_usage_usec: 11000000 });
  const readSandboxAllocation = vi.fn();
  const view = render(
    <CmaClientProvider client={testClient({ readAgentResources: read, readSandboxAllocation })}>
      <Resources
        availability={liveAvailability}
        agentId="agt_1"
        sandboxId="sbx_1"
        release="0.14.2"
      />
    </CmaClientProvider>,
  );
  const grid = screen.getByLabelText('Resources', { selector: 'dl' });
  expect(grid).toHaveAttribute('aria-busy', 'true');
  expect(grid.querySelectorAll('dd > .skeleton')).toHaveLength(4);
  expect(screen.getByRole('status', { name: 'Loading resource readings' })).toBeInTheDocument();
  await act(async () => {
    await Promise.resolve();
  });
  expect(grid).toHaveAttribute('aria-busy', 'false');
  expect(grid.querySelectorAll('dd > .skeleton')).toHaveLength(0);
  expect(screen.getByText('0.14.2')).toBeVisible();
  expect(screen.getByText('measuring')).toBeInTheDocument();
  expect(screen.getByText('1 GiB / 8 GiB')).toBeInTheDocument();
  expect(screen.getAllByRole('term').map((term) => term.textContent)).toEqual([
    'Uptime',
    'CPU',
    'Memory',
    'Runtime',
  ]);
  expect(screen.queryByRole('progressbar', { name: 'Context' })).not.toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(5000);
  });
  expect(screen.getByText('2 cores / 4 cores')).toBeInTheDocument();
  expect(screen.getByRole('progressbar', { name: 'CPU' })).toHaveAttribute('aria-valuenow', '2000');
  view.unmount();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(5000);
  });
  expect(read).toHaveBeenCalledTimes(2);
  expect(readSandboxAllocation).not.toHaveBeenCalled();
});

it.each([
  [1000, 1000, '1 core', '1 core'],
  [10, 1000, '0.01 cores', '1 core'],
  [0, 2000, '0 cores', '2 cores'],
])(
  'formats %s millicores of %s in the CPU reading and its accessible value',
  async (used, capacity, expectedUsed, expectedCapacity) => {
    vi.useFakeTimers();
    const sample = { ...reading, cpu_millis_limit: capacity };
    const readAgentResources = vi
      .fn()
      .mockResolvedValueOnce(sample)
      .mockResolvedValue({
        ...sample,
        uptime_ms: sample.uptime_ms + 5000,
        cpu_usage_usec: sample.cpu_usage_usec! + used * 5000,
      });
    render(
      <CmaClientProvider client={testClient({ readAgentResources })}>
        <Resources agentId="agt_1" sandboxId="sbx_1" availability={liveAvailability} />
      </CmaClientProvider>,
    );
    await act(async () => {});
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(screen.getByText(`${expectedUsed} / ${expectedCapacity}`)).toBeVisible();
    expect(screen.getByRole('progressbar', { name: 'CPU' })).toHaveAttribute(
      'aria-valuetext',
      `${expectedUsed} of ${expectedCapacity}`,
    );
  },
);

it('retains last readings and explicitly marks a failed refresh', async () => {
  vi.useFakeTimers();
  const read = vi.fn().mockResolvedValueOnce(reading).mockRejectedValue(new Error('offline'));
  render(
    <CmaClientProvider client={testClient({ readAgentResources: read })}>
      <Resources agentId="agt_1" sandboxId="sbx_1" availability={liveAvailability} />
    </CmaClientProvider>,
  );
  await act(async () => {
    await Promise.resolve();
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(5000);
  });
  expect(screen.getByText('1 GiB / 8 GiB')).toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Last reading; reconnecting');
  expect(screen.queryByText('Context · not reported')).not.toBeInTheDocument();
});

it('never displays a resource response for a different Agent', async () => {
  render(
    <CmaClientProvider
      client={testClient({
        readAgentResources: vi.fn().mockResolvedValue({ ...reading, agent_id: 'other' }),
      })}
    >
      <Resources agentId="agt_1" sandboxId="sbx_1" availability={liveAvailability} />
    </CmaClientProvider>,
  );
  expect(
    await screen.findByText('Usage readings are unavailable right now. Your Agent keeps working.'),
  ).toBeInTheDocument();
  expect(screen.queryByText('1 GiB / 8 GiB')).not.toBeInTheDocument();
  expect(screen.getAllByText('Not reported', { selector: 'dd' })).toHaveLength(4);
  expect(screen.getByLabelText('Resources', { selector: 'dl' })).toHaveAttribute(
    'aria-busy',
    'false',
  );
});

it.each([null, 4000])(
  'labels configured capacity per metric and prefers observed limits (%s)',
  async (cpuLimit) => {
    vi.useFakeTimers();
    const first = { ...reading, memory_bytes_limit: null, cpu_millis_limit: cpuLimit };
    const read = vi
      .fn()
      .mockResolvedValueOnce(first)
      .mockResolvedValue({
        ...first,
        uptime_ms: 15000,
        cpu_usage_usec: 11000000,
      });
    const readCapacity = vi
      .fn()
      .mockResolvedValue({ cpuMillis: 8000, memoryBytes: 16 * 1024 ** 3 });
    const client = testClient({
      readAgentResources: read,
      readSandboxAllocation: readCapacity,
    });
    const draw = () => (
      <CmaClientProvider client={client}>
        <Resources availability={liveAvailability} agentId="agt_1" sandboxId="sbx_1" />
      </CmaClientProvider>
    );
    const { rerender } = render(draw());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(screen.getByText('1 GiB / 16 GiB configured')).toBeInTheDocument();
    expect(screen.getByRole('progressbar', { name: 'Memory' })).toHaveAttribute(
      'aria-valuetext',
      '1 GiB of 16 GiB configured',
    );
    expect(screen.getByRole('progressbar', { name: 'CPU' })).toHaveAttribute(
      'aria-valuetext',
      cpuLimit === null ? '2 cores of 8 cores configured' : '2 cores of 4 cores',
    );
    rerender(draw());
    expect(readCapacity).toHaveBeenCalledOnce();
  },
);

it('leaves absolute readings without bars when the allocation cannot be read', async () => {
  render(
    <CmaClientProvider
      client={testClient({
        readAgentResources: vi
          .fn()
          .mockResolvedValue({ ...reading, memory_bytes_limit: null, cpu_millis_limit: null }),
        readSandboxAllocation: vi.fn().mockRejectedValue(new Error('forbidden')),
      })}
    >
      <Resources availability={liveAvailability} agentId="agt_1" sandboxId="sbx_1" />
    </CmaClientProvider>,
  );
  expect(await screen.findByText('1 GiB')).toBeInTheDocument();
  expect(screen.queryByRole('progressbar', { name: 'Memory' })).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toBeEmptyDOMElement();
});

it('ignores an old allocation response and never carries configured capacity into another Agent', async () => {
  let resolveOld: ((value: { cpuMillis: number; memoryBytes: number }) => void) | undefined;
  const readCapacity = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveOld = resolve;
        }),
    )
    .mockRejectedValue(new Error('not found'));
  const client = testClient({
    readAgentResources: vi.fn().mockImplementation(async (id: string) => ({
      ...reading,
      agent_id: id,
      memory_bytes_limit: null,
      cpu_millis_limit: null,
    })),
    readSandboxAllocation: readCapacity,
  });
  const draw = (agentId: string) => (
    <CmaClientProvider client={client}>
      <Resources agentId={agentId} sandboxId="sbx_1" availability={liveAvailability} />
    </CmaClientProvider>
  );
  const { rerender } = render(draw('agt_1'));
  await act(async () => {
    await Promise.resolve();
  });
  rerender(draw('agt_2'));
  await act(async () => {
    resolveOld?.({ cpuMillis: 8000, memoryBytes: 16 * 1024 ** 3 });
  });
  expect(screen.getByText('1 GiB')).toBeInTheDocument();
  expect(screen.queryByRole('progressbar', { name: 'Memory' })).not.toBeInTheDocument();
  expect(readCapacity.mock.calls[0]?.[1].signal.aborted).toBe(true);
});
