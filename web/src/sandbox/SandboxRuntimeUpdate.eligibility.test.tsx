import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { SandboxDetail, SandboxRuntimeUpdate as Update } from '../api/types';
import { agentClient } from '../test/agent';
import { SandboxRuntimeUpdate } from './SandboxRuntimeUpdate';

const latestVersion = 'registry.example/runtime:latest';
const unconfirmedWarning = 'The current Desktop runtime could not be confirmed.';
const update: Update = {
  currentVersion: 'registry.example/custom:pinned',
  latestVersion,
  state: 'up_to_date',
  updateAvailable: false,
  canUpdate: false,
  preservesHome: false,
  blockedReason: 'Managed runtime updates require a managed Sandbox image.',
};

function view(runtimeUpdate: Update, status: SandboxDetail['status'] = 'active', stale = false) {
  render(
    <SandboxRuntimeUpdate
      client={agentClient({ updateSandboxRuntime: vi.fn() })}
      sandboxId="sbx_1"
      ownerId="owner"
      observation={{ revision: 1, observedAt: '2026-09-05T00:00:00Z' }}
      update={runtimeUpdate}
      sandboxStatus={status}
      stale={stale}
      busy={false}
      onAccepted={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByText('Technical details', { selector: 'summary' }));
}

it.each([update.currentVersion, latestVersion, null])(
  'does not compare an ineligible image %s against managed runtime releases',
  (currentVersion) => {
    view({ ...update, currentVersion, completedAt: '2026-11-01T00:00:00Z' });
    expect(screen.getByText('Managed runtime updates unavailable')).toBeVisible();
    expect(screen.getByText('Runtime updates are unavailable right now.')).toBeVisible();
    expect(screen.queryByText(update.blockedReason!)).not.toBeInTheDocument();
    expect(screen.getByText('Latest managed runtime')).toBeVisible();
    expect(screen.getByText('Current runtime').nextElementSibling).toHaveTextContent(
      currentVersion ?? 'Not reported',
    );
    expect(screen.queryByText('Runtime updated')).not.toBeInTheDocument();
    expect(screen.queryByText('Runtime up to date')).not.toBeInTheDocument();
    expect(screen.queryByText('This Sandbox uses the latest runtime.')).not.toBeInTheDocument();
    expect(screen.queryByText(/automatic updates/i)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Update runtime' })).not.toBeInTheDocument();
    expect(
      screen
        .getByRole('region', { name: 'Runtime' })
        .querySelector('[data-state][aria-hidden="true"]'),
    ).toHaveAttribute('data-state', 'neutral');
  },
);

it('does not invent a custom image when the retained managed home is unavailable', () => {
  view({
    ...update,
    blockedReason:
      'Runtime updates require a retained managed home and its original runtime identity.',
  });
  expect(screen.getByText('Managed runtime updates unavailable')).toBeVisible();
  expect(screen.getByRole('region', { name: 'Runtime' })).not.toHaveTextContent('custom image');
});

it('shows current managed runtimes as up to date with their recorded image', () => {
  view({
    ...update,
    currentVersion: latestVersion,
    preservesHome: true,
    blockedReason: undefined,
  });
  expect(screen.getByText('Runtime up to date')).toBeVisible();
  expect(screen.getByText('Latest runtime')).toBeVisible();
  expect(screen.getByText('Current runtime').nextElementSibling).toHaveTextContent(latestVersion);
  expect(screen.getByText('Latest runtime').nextElementSibling).toHaveTextContent(latestVersion);
  expect(screen.queryByRole('button', { name: 'Update runtime' })).not.toBeInTheDocument();
});

it.each([
  ['retired', false, 'Environment retired'],
  ['active', true, 'Runtime status unavailable'],
] as const)('preserves %s lifecycle and stale status precedence', (status, stale, title) => {
  view(update, status, stale);
  expect(screen.getByText(title)).toBeVisible();
  expect(screen.queryByText('Managed runtime updates unavailable')).not.toBeInTheDocument();
});

it('uses the observed older version for the managed Desktop update', () => {
  view({
    ...update,
    imageOrigin: 'managed_desktop',
    currentVersion: 'registry.example/runtime:older',
    currentVersionConfirmed: true,
    state: 'available',
    updateAvailable: true,
    canUpdate: true,
    preservesHome: true,
    blockedReason: undefined,
  });
  expect(screen.getByText('Runtime update available')).toBeVisible();
  expect(screen.getByText('registry.example/runtime:older')).toBeVisible();
  expect(screen.getByText('Managed Agent')).toBeVisible();
});

it.each(['managed_desktop', 'managed_machine'] as const)(
  'recognizes a confirmed current version for a paused %s Sandbox',
  (imageOrigin) => {
    view(
      {
        ...update,
        imageOrigin,
        currentVersion: latestVersion,
        currentVersionConfirmed: true,
        preservesHome: true,
        blockedReason: undefined,
      },
      'paused',
    );
    expect(screen.getByRole('status')).toHaveTextContent('Runtime up to date');
  },
);

it('keeps a paused runtime without confirmation unconfirmed', () => {
  view(
    { ...update, currentVersion: latestVersion, preservesHome: true, blockedReason: undefined },
    'paused',
  );
  expect(screen.getByRole('status')).toHaveTextContent('Runtime version unconfirmed');
});

it.each([null, 'registry.example/runtime:last-seen'])(
  'keeps missing or stale Desktop observations (%s) distinct from an available update',
  (currentVersion) => {
    view({
      ...update,
      imageOrigin: 'managed_desktop',
      currentVersion,
      currentVersionConfirmed: false,
      preservesHome: true,
      blockedReason: undefined,
    });
    expect(screen.getByText('Runtime version unconfirmed')).toBeVisible();
    expect(screen.getByText(currentVersion ?? 'Not reported')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Update runtime' })).not.toBeInTheDocument();
  },
);

it.each(['Managed Machine runtime updates are disabled for this Sandbox.', undefined])(
  'shows the Machine lane and preserves the current manual update decision (%s)',
  (blockedReason) => {
    view({
      ...update,
      imageOrigin: 'managed_machine',
      currentVersionConfirmed: true,
      state: 'available',
      updateAvailable: true,
      preservesHome: true,
      canUpdate: blockedReason === undefined,
      blockedReason,
    });
    expect(screen.getByText('Managed Machine')).toBeVisible();
    const action = screen.getByRole('button', { name: 'Update runtime' });
    if (blockedReason) {
      expect(action).toBeDisabled();
      expect(action).toHaveAccessibleDescription('Runtime updates are unavailable right now.');
      expect(screen.queryByText(blockedReason)).not.toBeInTheDocument();
    } else {
      expect(action).toBeEnabled();
      expect(action).not.toHaveAccessibleDescription();
    }
    expect(screen.queryByText(/automatic updates/i)).not.toBeInTheDocument();
  },
);

it('keeps a failed Sandbox from offering a manual runtime update', () => {
  const failure = 'Runtime updates are blocked by the Sandbox failure.';
  view(
    {
      ...update,
      imageOrigin: 'managed_agent',
      currentVersion: 'registry.example/runtime:older',
      updateAvailable: true,
      state: 'available',
      preservesHome: true,
      blockedReason: failure,
    },
    'failed',
  );
  expect(screen.getByRole('status')).toHaveTextContent('Runtime update unavailable');
  expect(screen.getByText(/Runtime updates are blocked by the Sandbox failure/)).toBeVisible();
  const action = screen.getByRole('button', { name: 'Update runtime' });
  expect(action).toBeDisabled();
  expect(action).toHaveAccessibleDescription(
    'Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure.',
  );
  expect(screen.queryByText(/automatic updates/i)).not.toBeInTheDocument();
});

it('withholds up-to-date status and update action until Desktop runtime confirmation', () => {
  view({
    ...update,
    imageOrigin: 'managed_desktop',
    currentVersion: latestVersion,
    currentVersionConfirmed: false,
    preservesHome: true,
    blockedReason: undefined,
  });
  expect(screen.getByRole('status')).toHaveTextContent('Runtime version unconfirmed');
  expect(screen.getByText(unconfirmedWarning)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Update runtime' })).not.toBeInTheDocument();
  expect(screen.queryByText(/automatic updates/i)).not.toBeInTheDocument();
  expect(screen.queryByText(/Daily at/)).not.toBeInTheDocument();
});

it.each([unconfirmedWarning, 'Managed Machine runtime updates are disabled for this Sandbox.'])(
  'shows one warning while Shared desktop resumes with reason %s',
  (blockedReason) => {
    view(
      {
        ...update,
        imageOrigin: 'managed_machine',
        currentVersion: null,
        currentVersionConfirmed: false,
        preservesHome: true,
        blockedReason,
      },
      'reviving',
    );

    expect(screen.getByRole('status')).toHaveTextContent('Runtime version unconfirmed');
    expect(screen.getAllByText(unconfirmedWarning, { exact: true })).toHaveLength(1);
    expect(screen.getByText('Runtime updates are unavailable right now.')).toBeVisible();
    if (blockedReason !== unconfirmedWarning)
      expect(screen.queryByText(blockedReason, { exact: true })).not.toBeInTheDocument();
    expect(
      screen.getByText('Your existing home disk, files and conversations are preserved.'),
    ).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Update runtime' })).not.toBeInTheDocument();
  },
);

it('shows the queued update and keeps duplicate admission disabled', () => {
  view({
    ...update,
    imageOrigin: 'managed_agent',
    state: 'queued',
    updateAvailable: true,
    preservesHome: true,
    blockedReason: undefined,
  });
  expect(screen.getByRole('status')).toHaveTextContent('Runtime update queued');
  expect(screen.getByText(/Waiting for current Agent turns, work and approvals/)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Update queued' })).toBeDisabled();
  expect(screen.queryByText(/automatic updates/i)).not.toBeInTheDocument();
});
