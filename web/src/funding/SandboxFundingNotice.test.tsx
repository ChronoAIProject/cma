import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { renderWithQueryClient } from '../test/query';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { SandboxStanding } from '@cma/client';
import { SandboxFundingContext, type SandboxFunding } from '../data/sandboxStanding';
import { SandboxFundingNotice } from './SandboxFundingNotice';
import { UsageDialog } from '../usage/UsageDialog';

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
  scope: { scopeId: 'local-owner' },
  previous: standing,
  enabled: true,
  hasCurrentLease: true,
  blocked: true,
  canSpend: () => false,
  canFollowReturn: () => false,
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
  const jump = screen.getByRole('button', { name: 'Billing managed by NyxID' });
  jump.focus();
  await user.keyboard('{Enter}');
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

it('keeps the eligible action and its focus through a held background poll', async () => {
  const eligible: SandboxStanding = { ...standing, funding_state: 'normal', reason_code: 'ok' };
  const openSandboxes = vi.fn();
  const consumeBillingReturn = vi.fn();
  const current: SandboxFunding = {
    ...funding,
    standing: eligible,
    previous: eligible,
    blocked: false,
    canSpend: () => true,
    recheck: async () => eligible,
  };
  const dialog = (value: SandboxFunding, billingReturn = false) => (
    <SandboxFundingContext value={value}>
      <UsageDialog
        open
        billingReturn={billingReturn}
        consumeBillingReturn={consumeBillingReturn}
        onClose={vi.fn()}
        openPersonalSandboxes={openSandboxes}
      />
    </SandboxFundingContext>
  );
  const { rerender } = renderWithQueryClient(dialog(current, true));
  await waitFor(() => expect(consumeBillingReturn).toHaveBeenCalledOnce());
  rerender(dialog(current));
  const action = screen.getByRole('button', { name: 'Open your Sandboxes' });
  action.focus();
  rerender(dialog({ ...current, standing: undefined, checking: true }));
  expect(screen.getByText(/Billing status updated/)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Open your Sandboxes' })).toBe(action);
  expect(action).toHaveFocus();
  await userEvent.setup().keyboard('{Enter}');
  expect(openSandboxes).toHaveBeenCalledOnce();
  rerender(dialog({ ...current, standing: undefined, hasCurrentLease: false, unavailable: true }));
  expect(screen.queryByRole('button', { name: 'Open your Sandboxes' })).toBeNull();
});

it('keeps the outage and its retry control during a background fetch', () => {
  const unavailable: SandboxFunding = { ...funding, standing: undefined, unavailable: true };
  const { rerender } = render(<SandboxFundingNotice funding={unavailable} />);
  const retry = screen.getByRole('button', { name: 'Retry billing check' });
  retry.focus();
  rerender(<SandboxFundingNotice funding={{ ...unavailable, checking: true }} />);
  expect(screen.getByText('Billing status is temporarily unavailable')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Retry billing check' })).toBe(retry);
  expect(retry).toHaveFocus();
  expect(screen.queryByRole('link', { name: 'Top up in NyxID' })).toBeNull();
});
