import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import {
  needsNavigationConfirmation,
  registerNavigationGuard,
  releaseNavigationGuard,
} from '../routing/navigationGuard';
import { clearPersistedOnSignOut } from '../state/persisted';
import { draft } from './fixtures';
import { useWizardForm } from './wizardForm';
import { blankContent } from './model';

afterEach(() => {
  releaseNavigationGuard();
  clearPersistedOnSignOut();
});

it('restores unsaved edits for the same owner and revision and protects them from navigation', async () => {
  const first = renderHook(() => useWizardForm('fixture-owner', draft, {}, 0));
  act(() => {
    first.result.current.form.setValue('content.presentation.title', 'Restored title', {
      shouldDirty: true,
    });
  });
  expect(needsNavigationConfirmation({ url: '/elsewhere', state: null })).toBe(true);
  first.unmount();
  const second = renderHook(() => useWizardForm('fixture-owner', draft, {}, 0));
  await waitFor(() =>
    expect(second.result.current.content.presentation.title).toBe('Restored title'),
  );
  expect(needsNavigationConfirmation({ url: '/elsewhere', state: null })).toBe(true);
  second.unmount();
  const third = renderHook(() => useWizardForm('different-owner', draft, {}, 0));
  expect(third.result.current.content.presentation.title).toBe(draft.draft.presentation.title);
});

it('clears submitted drafts and stores the next edit against the saved revision', async () => {
  const first = renderHook(() => useWizardForm('fixture-owner', draft, {}, 0));
  act(() =>
    first.result.current.form.setValue('content.presentation.title', 'Saved edit', {
      shouldDirty: true,
    }),
  );
  const updated = { ...draft, draft_version: draft.draft_version + 1 };
  act(() => first.result.current.resetSaved(updated));
  expect(needsNavigationConfirmation({ url: '/elsewhere', state: null })).toBe(false);
  act(() =>
    first.result.current.form.setValue('content.presentation.title', 'Later edit', {
      shouldDirty: true,
    }),
  );
  first.unmount();
  const second = renderHook(() => useWizardForm('fixture-owner', updated, {}, 0));
  await waitFor(() => expect(second.result.current.content.presentation.title).toBe('Later edit'));
});

it.each(['save', 'discard'] as const)(
  'releases only the Trigger navigation guard after %s',
  (operation) => {
    const otherTarget = { url: '/other-editor', state: null };
    const triggerTarget = { url: '/trigger-list', state: null };
    const unregister = registerNavigationGuard({
      leaves: (target) => target.url === otherTarget.url,
      showConfirmation: () => {},
    });
    const { result } = renderHook(() => useWizardForm('fixture-owner', draft, {}, 0));
    act(() => {
      result.current.form.setValue('content.presentation.title', 'Dirty Trigger', {
        shouldDirty: true,
      });
    });
    expect(needsNavigationConfirmation(triggerTarget)).toBe(true);
    expect(needsNavigationConfirmation(otherTarget)).toBe(true);
    act(() => {
      if (operation === 'save')
        result.current.resetSaved({ ...draft, draft_version: draft.draft_version + 1 });
      else result.current.discardDraft();
    });
    expect(needsNavigationConfirmation(triggerTarget)).toBe(false);
    expect(needsNavigationConfirmation(otherTarget)).toBe(true);
    unregister();
    expect(needsNavigationConfirmation(otherTarget)).toBe(false);
  },
);

it('validates the content step independently and reports all fields in the second quick message', () => {
  const { result } = renderHook(() => useWizardForm('fixture-owner', undefined, {}, 0));
  const content = blankContent();
  act(() =>
    result.current.form.setValue('content', {
      ...content,
      presentation: { ...content.presentation, title: 'Example' },
      quick_messages: [
        { name: 'First', description: 'Description', text: 'Text' },
        { name: 'First', description: '', text: '' },
      ],
    }),
  );
  act(() => expect(result.current.validateCurrentStep(0)).toBe(true));
  act(() => expect(result.current.validateCurrentStep(2)).toBe(false));
  expect(result.current.errors).toMatchObject({
    'quick_messages.1.name': 'Give each quick message a different name.',
    'quick_messages.1.description': 'Each quick message needs a description within 2,000 bytes.',
    'quick_messages.1.text': 'Each quick message needs message text within 32,768 bytes.',
  });
});

it('revalidates dependent quick-message names and keeps unrelated errors', () => {
  const { result } = renderHook(() => useWizardForm('fixture-owner', undefined, {}, 0));
  act(() => {
    result.current.form.setValue('content', {
      ...blankContent(),
      quick_messages: [
        { name: 'Same', description: 'First description', text: 'First text' },
        { name: 'Same', description: '', text: 'Second text' },
      ],
    });
    expect(result.current.validateCurrentStep(2)).toBe(false);
  });
  expect(result.current.errors).toMatchObject({
    'presentation.title': 'Enter a title of 1 to 120 bytes.',
    'quick_messages.1.name': 'Give each quick message a different name.',
  });
  act(() => {
    result.current.updateContent((content) => ({
      ...content,
      quick_messages: content.quick_messages?.map((message, index) =>
        index === 0 ? { ...message, name: 'First' } : message,
      ),
    }));
  });
  expect(result.current.errors['quick_messages.1.name']).toBeUndefined();
  expect(result.current.errors).toMatchObject({
    'presentation.title': 'Enter a title of 1 to 120 bytes.',
    'quick_messages.1.description': 'Each quick message needs a description within 2,000 bytes.',
  });
});
