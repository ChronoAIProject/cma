import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { SandboxStatus } from '@cma/client';
import { SandboxDetail } from './SandboxDetail';
import { detail, operatorClient } from './testFixtures';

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
