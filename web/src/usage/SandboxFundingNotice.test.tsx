import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { renderWithQueryClient } from '../test/query';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { SandboxStanding } from '@cma/client';
import { SandboxFundingContext, type SandboxFunding } from '../data/sandboxStanding';
import { SandboxFundingNotice } from './SandboxFundingNotice';
import { UsageDialog } from './UsageDialog';

beforeEach(() => {
  vi.stubEnv('VITE_CMA_NYXID_CHECKOUT_ORIGIN', 'https://identity.example');
});
afterEach(() => {
  vi.unstubAllEnvs();
});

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
  top_up_url:
    'https://identity.example/billing/top-up?return_to=' +
    encodeURIComponent(window.location.origin + '/usage?billing_return=1'),
};

const funding: SandboxFunding = {
  standing,
  scope: {},
  previous: standing,
  enabled: true,
  hasCurrentLease: true,
  blocked: true,
  canSpend: () => false,
  checking: false,
  unavailable: false,
  recheck: vi.fn(async () => undefined),
  reportRefusal: vi.fn(),
};

it('describes a restriction at account level until a current paused Sandbox is known', () => {
  const { rerender } = render(<SandboxFundingNotice funding={funding} />);
  expect(screen.getByText('Your account is restricted.')).toBeVisible();
  expect(screen.queryByText(/pausing your Sandbox|Sandbox is paused/i)).toBeNull();
  expect(screen.queryByText(/Retained disk continues to be billed/)).toBeNull();

  rerender(<SandboxFundingNotice funding={funding} paused />);
  expect(screen.getByText('Your Sandbox is paused.')).toBeVisible();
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

it('keeps the restriction visible during return checks and withdraws checkout until confirmed', () => {
  const pending: SandboxFunding = {
    ...funding,
    standing: undefined,
    checking: true,
    unavailable: true,
  };
  const { rerender } = render(<SandboxFundingNotice funding={pending} usage returning />);
  expect(screen.getByText('Your account is restricted.')).toBeVisible();
  expect(screen.getByText('Last confirmed billing status.')).toBeVisible();
  expect(screen.getByText('Checking billing status…')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Top up in NyxID' })).toBeNull();

  rerender(<SandboxFundingNotice funding={{ ...pending, checking: false, unavailable: true }} />);
  expect(screen.getByText('Billing status is temporarily unavailable')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Retry billing check' })).toBeEnabled();
  expect(screen.queryByRole('link', { name: 'Top up in NyxID' })).toBeNull();
});
