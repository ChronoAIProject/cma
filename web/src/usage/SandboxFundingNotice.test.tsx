import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { renderWithQueryClient } from '../test/query';
import { expect, it, vi } from 'vitest';
import type { SandboxStanding } from '@cma/client';
import { SandboxFundingContext, type SandboxFunding } from '../data/sandboxStanding';
import { SandboxFundingNotice } from './SandboxFundingNotice';
import { UsageDialog } from './UsageDialog';

const standing: SandboxStanding = {
  schema_version: 1,
  owner_ref: { issuer: 'https://identity.example', subject: 'local-owner', kind: 'user' },
  account_ref: 'fixture-account',
  service_id: 'cma-sandbox',
  standing_revision: '42',
  policy_version: 'fixture-policy',
  funding_state: 'restricted',
  reason_code: 'buffer_exceeded',
  observed_at_ms: '1760000000000',
  valid_until_ms: '1760000030000',
  allowed_actions: ['read_history', 'download_files', 'delete_sandbox', 'top_up'],
  usage_watermark: 'fixture-cursor',
  top_up_url: 'https://identity.example/billing/top-up',
};

const funding: SandboxFunding = {
  standing,
  previous: standing,
  enabled: true,
  blocked: true,
  checking: false,
  unavailable: false,
  recheck: vi.fn(async () => {}),
  reportRefusal: vi.fn(),
};

it('describes a restriction at account level until a current paused Sandbox is known', () => {
  const { rerender } = render(<SandboxFundingNotice funding={funding} />);
  expect(screen.getByText('Your account is restricted.')).toBeVisible();
  expect(screen.queryByText(/pausing your Sandbox|Sandbox is paused/i)).toBeNull();
  expect(screen.queryByText(/Retained disk continues to be billed/)).toBeNull();

  rerender(<SandboxFundingNotice funding={funding} paused />);
  expect(screen.getByText('Your Sandbox is paused. Top up, then select Resume.')).toBeVisible();
  expect(screen.getByText(/Retained disk continues to be billed/)).toBeVisible();
});

it('adds a Billing destination without moving existing focus, and recovers focus when it disappears', async () => {
  const user = userEvent.setup();
  const onClose = vi.fn();
  const dialog = (value: SandboxFunding | undefined) => (
    <SandboxFundingContext value={value}>
      <UsageDialog open onClose={onClose} />
    </SandboxFundingContext>
  );
  const { rerender } = renderWithQueryClient(dialog(undefined));
  const close = screen.getByRole('button', { name: 'Close' });
  expect(close).toHaveFocus();
  expect(screen.queryByRole('region', { name: 'Billing' })).toBeNull();

  rerender(dialog(funding));
  expect(close).toHaveFocus();
  await user.click(screen.getByRole('link', { name: 'Billing managed by NyxID' }));
  expect(screen.getByRole('heading', { name: 'Billing' })).toHaveFocus();

  rerender(dialog(undefined));
  expect(screen.queryByRole('region', { name: 'Billing' })).toBeNull();
  expect(close).toHaveFocus();
});
