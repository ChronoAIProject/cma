import { expect, it, vi } from 'vitest';
import { CreateAccountError } from '../auth/createAccount';
import { draft, publisherFixture } from './fixtures';
import { blankContent } from './model';
import { DesktopSelectionMismatch, prepareWizardSave } from './saveDraft';
import { publisherFailure } from './transaction';

const standard = blankContent();
const content = {
  ...standard,
  target: {
    ...standard.target,
    inline: { ...standard.target.inline!, machine_included: true },
  },
};
const plan = {
  action: 'publish' as const,
  content,
  source: { label: 'Example', source_url: 'https://example.org' },
  step: 4,
};
const command = { idempotencyKey: 'synthetic-command' };
const olderDraft = { ...draft, draft: standard };

it('checks the current account before creating a shared desktop draft', async () => {
  const { client, triggers } = publisherFixture();
  const failure = new CreateAccountError('account');
  const checkAccount = vi.fn().mockRejectedValue(failure);
  const save = prepareWizardSave(client, undefined, plan, checkAccount);
  await expect(save(command, vi.fn())).rejects.toBe(failure);
  expect(checkAccount).toHaveBeenCalledOnce();
  expect(triggers.create).not.toHaveBeenCalled();
  expect(triggers.createPlacement).not.toHaveBeenCalled();
  expect(triggers.publish).not.toHaveBeenCalled();
  expect(publisherFailure(failure)).toMatchObject({ message: failure.message });
});

it('keeps the created draft identity but stops before placement or publication on a missing desktop', async () => {
  const { client, triggers } = publisherFixture();
  triggers.create.mockResolvedValueOnce(olderDraft);
  const checkpoint = vi.fn();
  const save = prepareWizardSave(client, undefined, plan, async () => {});
  await expect(save(command, checkpoint)).rejects.toBeInstanceOf(DesktopSelectionMismatch);
  expect(checkpoint).toHaveBeenCalledWith({ document: olderDraft });
  expect(triggers.createPlacement).not.toHaveBeenCalled();
  expect(triggers.publish).not.toHaveBeenCalled();
  expect(publisherFailure(new DesktopSelectionMismatch(false))).toMatchObject({
    field: 'target.inline.machine_included',
    uncertain: false,
  });
});

it('checks recovered progress against the retained desktop selection', async () => {
  const { client, triggers } = publisherFixture();
  const save = prepareWizardSave(client, undefined, plan, async () => {}, { document: olderDraft });
  await expect(save(command, vi.fn())).rejects.toBeInstanceOf(DesktopSelectionMismatch);
  expect(triggers.create).not.toHaveBeenCalled();
  expect(triggers.createPlacement).not.toHaveBeenCalled();
  expect(triggers.publish).not.toHaveBeenCalled();
});

it('does not report a published revision that lost its shared desktop as successful', async () => {
  const { client, triggers } = publisherFixture();
  triggers.publish.mockResolvedValueOnce({
    trigger_id: draft.id,
    availability: 'published',
    public_id: 'public-example',
    revision: 1,
    content: standard,
    digest: 'synthetic',
    published_at: draft.created_at,
  });
  const save = prepareWizardSave(client, undefined, plan, async () => {});
  await expect(save(command, vi.fn())).rejects.toBeInstanceOf(DesktopSelectionMismatch);
  expect(triggers.publish).toHaveBeenCalledOnce();
  expect(publisherFailure(new DesktopSelectionMismatch(true))).toMatchObject({ uncertain: true });
});
