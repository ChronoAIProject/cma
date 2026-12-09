import { fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { AdminSandboxDetail, SandboxStatus } from '@cma/client';
import { SandboxDetail } from './SandboxDetail';
import { detail, now, operatorClient } from './testFixtures';

const alwaysOnLabel = 'Keep this Sandbox running when automatic pause is enabled';

function sandboxDetailWith(status: SandboxStatus, alwaysOn?: boolean, revision = 1) {
  return {
    ...detail,
    sandbox: {
      ...detail.sandbox,
      status,
      revision,
      profile: {
        ...detail.sandbox.profile,
        always_on: alwaysOn,
      },
    },
  };
}

describe('SandboxDetail Always on control', () => {
  it.each([
    ['retiring', false, 'Automatic pause no longer applies while this Sandbox is retiring.'],
    ['retiring', true, 'Automatic pause no longer applies while this Sandbox is retiring.'],
    ['retired', false, 'Automatic pause no longer applies to a retired Sandbox.'],
    ['retired', true, 'Automatic pause no longer applies to a retired Sandbox.'],
  ] as const)(
    'disables Always on and explains why for %s Sandboxes (always_on=%s)',
    async (status, alwaysOn, explanation) => {
      const client = operatorClient();
      const user = userEvent.setup();
      client.admin.readSandbox.mockResolvedValue(sandboxDetailWith(status, alwaysOn));

      render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

      const checkbox = (await screen.findByLabelText(alwaysOnLabel)) as HTMLInputElement;
      expect(checkbox.checked).toBe(alwaysOn);
      expect(checkbox).toBeDisabled();
      expect(checkbox).toHaveAccessibleDescription(explanation);
      expect(screen.getByText(explanation)).toBeInTheDocument();

      await user.click(checkbox);
      fireEvent.click(checkbox);
      fireEvent.change(checkbox, { target: { checked: !alwaysOn } });
      expect(client.admin.setSandboxAlwaysOn).not.toHaveBeenCalled();
    },
  );

  it.each(['active', 'paused', 'failed'] as const)(
    'keeps Always on enabled and advances revision optimistically for %s Sandboxes',
    async (status) => {
      const client = operatorClient();
      const user = userEvent.setup();
      client.admin.readSandbox.mockResolvedValue(sandboxDetailWith(status, false, 3));

      render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

      const checkbox = (await screen.findByLabelText(alwaysOnLabel)) as HTMLInputElement;
      expect(checkbox).toBeEnabled();
      expect(checkbox).not.toBeChecked();
      expect(checkbox).not.toHaveAttribute('aria-describedby');
      expect(screen.queryByText(/Automatic pause no longer applies/)).not.toBeInTheDocument();

      await user.click(checkbox);
      await waitFor(() => expect(checkbox).toBeChecked());
      expect(client.admin.setSandboxAlwaysOn).toHaveBeenNthCalledWith(
        1,
        detail.sandbox.id,
        { always_on: true, expected_revision: 3 },
        {},
      );

      await user.click(checkbox);
      await waitFor(() => expect(checkbox).not.toBeChecked());
      expect(client.admin.setSandboxAlwaysOn).toHaveBeenNthCalledWith(
        2,
        detail.sandbox.id,
        { always_on: false, expected_revision: 4 },
        {},
      );
    },
  );

  it('disables Always on after refresh observes transition to retired', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    client.admin.readSandbox
      .mockResolvedValueOnce(sandboxDetailWith('active', true, 2))
      .mockResolvedValueOnce(sandboxDetailWith('retired', true, 3));

    render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

    const checkbox = (await screen.findByLabelText(alwaysOnLabel)) as HTMLInputElement;
    expect(checkbox).toBeEnabled();
    expect(checkbox).toBeChecked();

    await user.click(screen.getByRole('button', { name: 'Refresh details' }));
    await waitFor(() => expect(checkbox).toBeDisabled());
    expect(checkbox).toBeChecked();
    expect(checkbox).toHaveAccessibleDescription(
      'Automatic pause no longer applies to a retired Sandbox.',
    );
    expect(client.admin.setSandboxAlwaysOn).not.toHaveBeenCalled();
  });
});

describe('SandboxDetail lifecycle status presentation', () => {
  it.each(['active', 'paused'] as const)(
    'shows Runtime update needs attention after rollback to %s',
    async (status) => {
      const client = operatorClient();
      const parked: AdminSandboxDetail = {
        ...detail,
        sandbox: { ...detail.sandbox, status },
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          result: {
            state: 'failed',
            code: 'runtime_update_parked',
            operation_id: 'settled-update',
            started_at: now,
            continuing: false,
            actions: ['observe'],
          },
        },
      };
      client.admin.readSandbox.mockResolvedValue(parked);

      render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

      const badge = await screen.findByText('Runtime update needs attention');
      expect(badge).toBeVisible();
      expect(badge.closest('.badge')).toHaveAttribute('data-tone', 'error');
      expect(screen.queryByText('Updating runtime')).not.toBeInTheDocument();
      expect(screen.queryByText(status)).not.toBeInTheDocument();
    },
  );

  it('keeps the running badge when a parked result belongs to a prior operation', async () => {
    const client = operatorClient();
    const priorResult: AdminSandboxDetail = {
      ...detail,
      sandbox: { ...detail.sandbox, status: 'rotating' },
      lifecycle: {
        pause: { allowed: false },
        revive: { allowed: false },
        operation: { op_id: 'current', op_kind: 'update_sandbox_image', phase: 'executing' },
        result: {
          state: 'failed',
          code: 'runtime_update_parked',
          operation_id: 'previous',
          started_at: now,
          continuing: false,
          actions: ['observe'],
        },
      },
      runtime_update: {
        current_version: 'runtime-1',
        latest_version: 'runtime-2',
        update_available: true,
        state: 'failed',
        can_update: true,
        started_at: now,
        preserves_home: true,
      },
    };
    client.admin.readSandbox.mockResolvedValue(priorResult);

    render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

    const badge = await screen.findByText('Updating runtime');
    expect(badge.closest('.badge')).toHaveAttribute('data-tone', 'active');
    expect(screen.queryByText('Runtime update needs attention')).not.toBeInTheDocument();
  });

  it('shows canonical badges for active update, live, and failed sandboxes', async () => {
    const client = operatorClient();
    client.admin.readSandbox
      .mockResolvedValueOnce({
        ...detail,
        sandbox: { ...detail.sandbox, status: 'rotating' },
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          operation: { op_id: 'current', op_kind: 'update_sandbox_image', phase: 'executing' },
          result: {
            state: 'in_progress',
            operation_id: 'current',
            started_at: now,
            continuing: true,
            actions: ['observe'],
          },
        },
      })
      .mockResolvedValueOnce(sandboxDetailWith('active'))
      .mockResolvedValueOnce(sandboxDetailWith('failed'));

    const user = userEvent.setup();
    render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);

    expect(screen.getByRole('status', { name: 'Loading details' })).toHaveAttribute(
      'aria-live',
      'polite',
    );
    expect((await screen.findByText('Updating runtime')).closest('.badge')).toHaveAttribute(
      'data-tone',
      'active',
    );
    expect(screen.queryByRole('status', { name: 'Loading details' })).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Refresh details' }));
    expect((await screen.findByText('Live')).closest('.badge')).toHaveAttribute(
      'data-tone',
      'neutral',
    );
    await user.click(screen.getByRole('button', { name: 'Refresh details' }));
    expect((await screen.findByText('Needs attention')).closest('.badge')).toHaveAttribute(
      'data-tone',
      'error',
    );
  });
});

it.each([
  ['retryable_transient', 'Retryable failure'],
  ['terminal_validation', 'Permanent failure'],
  ['terminal_security', 'Security failure'],
  ['resource_quota', 'Resource limit'],
  ['service_not_granted', 'Service access required'],
  ['unrecognized_class', 'Unknown failure category'],
])(
  'uses the same readable failure category in the summary and timeline for %s',
  async (category, label) => {
    const client = operatorClient();
    client.admin.readSandbox.mockResolvedValue({
      ...detail,
      sandbox: { ...detail.sandbox, failure: { class: category, detail: 'Summary diagnostic' } },
    });
    client.admin.sandboxEvents.mockResolvedValue([
      {
        sandbox_id: detail.sandbox.id,
        seq: 1,
        appended_at: now,
        kind: { type: 'failed', failure: { class: category, detail: 'Timeline diagnostic' } },
      },
    ]);
    render(<SandboxDetail client={client} id={detail.sandbox.id} onClose={vi.fn()} />);
    expect(await screen.findByText('Summary diagnostic')).toBeVisible();
    expect(screen.getByText('Timeline diagnostic')).toBeVisible();
    expect(screen.getAllByText(label)).toHaveLength(2);
    expect(screen.queryByText(category)).not.toBeInTheDocument();
  },
);
