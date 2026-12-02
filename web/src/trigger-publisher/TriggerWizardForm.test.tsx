import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import {
  needsNavigationConfirmation,
  registerNavigationGuard,
  releaseNavigationGuard,
} from '../routing/navigationGuard';
import { clearPersistedOnSignOut } from '../state/persisted';
import { TriggerPublisherPage } from './TriggerPublisherPage';
import { publisherFixture } from './fixtures';

afterEach(() => {
  releaseNavigationGuard();
  clearPersistedOnSignOut();
});

const unrelatedDestination = { url: '/docs', state: null };
const triggerDestination = { url: '/triggers/manage/another', state: null };

function protectUnrelatedEditor() {
  registerNavigationGuard({
    leaves: (target) => target.url === unrelatedDestination.url,
    showConfirmation: vi.fn(),
  });
}

it('advances on Enter in a field, keeps invalid indexed rows focused, and retries after editing', async () => {
  const fixture = publisherFixture();
  const actor = userEvent.setup();
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  const model = await screen.findByRole('textbox', { name: 'Model' });
  await actor.type(model, 'example-model{Enter}');
  expect(screen.getByRole('heading', { name: 'When someone clicks again' })).toHaveFocus();
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  await actor.type(screen.getByRole('textbox', { name: 'title' }), 'Example');
  const add = screen.getByRole('button', { name: 'Add quick message' });
  await actor.click(add);
  const first = within(screen.getByRole('group', { name: 'Quick message 1' }));
  await actor.type(first.getByLabelText('Name'), 'First');
  await actor.type(first.getByLabelText('Description'), 'Description');
  await actor.type(first.getByLabelText('Message text'), 'Text');
  await actor.click(add);
  const second = within(screen.getByRole('group', { name: 'Quick message 2' }));
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  expect(second.getByLabelText('Name')).toHaveFocus();
  for (const label of ['Name', 'Description', 'Message text'])
    expect(second.getByLabelText(label)).toHaveAttribute('aria-invalid', 'true');
  expect(first.getByLabelText('Name')).not.toHaveAttribute('aria-invalid');
  await actor.type(second.getByLabelText('Name'), 'Second');
  expect(second.getByLabelText('Name')).not.toHaveAttribute('aria-invalid');
  expect(second.getByLabelText('Description')).toHaveAttribute('aria-invalid', 'true');
  expect(second.getByLabelText('Message text')).toHaveAttribute('aria-invalid', 'true');
  await actor.type(second.getByLabelText('Description'), 'Description');
  expect(second.getByLabelText('Description')).not.toHaveAttribute('aria-invalid');
  expect(second.getByLabelText('Message text')).toHaveAttribute('aria-invalid', 'true');
  await actor.type(second.getByLabelText('Message text'), 'Text');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  expect(screen.getByRole('heading', { name: 'Where it lives' })).toHaveFocus();
  expect(fixture.triggers.create).not.toHaveBeenCalled();
});

it('confirms a same-route new Trigger before discarding the local draft', async () => {
  protectUnrelatedEditor();
  const fixture = publisherFixture();
  const actor = userEvent.setup();
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  const model = await screen.findByRole('textbox', { name: 'Model' });
  await actor.type(model, 'example-model');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(true);
  await actor.click(screen.getByRole('button', { name: 'New Trigger' }));
  expect(screen.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Stay' }));
  expect(model).toHaveValue('example-model');
  await actor.click(screen.getByRole('button', { name: 'New Trigger' }));
  await actor.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(await screen.findByRole('textbox', { name: 'Model' })).toHaveValue('');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(false);
  expect(needsNavigationConfirmation(unrelatedDestination)).toBe(true);
  expect(fixture.triggers.create).not.toHaveBeenCalled();
});

it('releases the saved Trigger’s guard while other drafts still require confirmation', async () => {
  protectUnrelatedEditor();
  const fixture = publisherFixture();
  const actor = userEvent.setup();
  const navigate = vi.fn();
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />,
  );
  await actor.type(await screen.findByRole('textbox', { name: 'Model' }), 'example-model{Enter}');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  await actor.type(screen.getByRole('textbox', { name: 'title' }), 'Guarded draft');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(true);

  await actor.click(screen.getByRole('button', { name: 'Save draft' }));
  await screen.findByText('Draft version 1 saved');
  expect(navigate).toHaveBeenCalledOnce();
  expect(needsNavigationConfirmation(triggerDestination)).toBe(false);
  expect(needsNavigationConfirmation(unrelatedDestination)).toBe(true);
});
