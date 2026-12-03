import { useEffect, useRef, useState, type SetStateAction } from 'react';
import { flushSync } from 'react-dom';
import { get, useForm, useWatch, type FieldErrors, type FieldPath } from 'react-hook-form';
import { triggerContent } from '../api-client/trigger-authoring/types';
import { object, text } from '../api-client/schema';
import type { TriggerContent, TriggerDocument } from '@cma/client';
import { createDraftsStore } from '../state/drafts';
import { newTriggerDraftScope, type TriggerCreateBinding } from '../state/triggerCreateRecovery';
import { formDraftDefaults, useFormDraft } from '../ui/forms/useFormDraft';
import { setFormIssues, structuredResolver, triggerFormStep } from '../ui/forms/structuredResolver';
import { validationResult, type FormIssue } from '../ui/forms/structuredValidation';
import { blankContent, quickMessageIssues, validateStep, type SelectedProfiles } from './model';
import {
  emptySourceDraft,
  hasSourceDraft,
  validateSourceDraft,
  type SourceDraft,
} from './sourceDraft';

export const newTriggerIntent = Symbol('new-trigger');

type WizardValues = { content: TriggerContent; source: SourceDraft };

const parse = object({
  content: triggerContent,
  source: object({ label: text, source_url: text }),
});

function contentIssues(
  step: number,
  content: TriggerContent,
  profiles: SelectedProfiles,
): FormIssue[] {
  const errors = Object.entries(validateStep(step, content, profiles)).filter(
    ([name]) => name !== 'quick_messages',
  );
  if (step === 2)
    errors.push(
      ...quickMessageIssues(content.quick_messages ?? []).map(
        ({ path, message }): [string, string] => [path, message],
      ),
    );
  return errors.map(([name, message]) => ({
    path: ['content', ...name.split('.').map((part) => (/^\d+$/.test(part) ? Number(part) : part))],
    code: 'authoring',
    message,
  }));
}

function sourceIssues(source: SourceDraft, count: number): FormIssue[] {
  const error = hasSourceDraft(source) ? validateSourceDraft(source, count) : undefined;
  return error
    ? [{ path: ['source', error.field], code: 'authoring', message: error.message }]
    : [];
}

function messages(errors: FieldErrors<WizardValues>['content']): Record<string, string> {
  const result: Record<string, string> = {};
  const visit = (value: unknown, path: string) => {
    if (!value || typeof value !== 'object') return;
    if ('message' in value && typeof value.message === 'string') {
      result[path] = value.message;
      return;
    }
    for (const [key, child] of Object.entries(value)) {
      visit(child, key === 'root' ? path : [path, key].filter(Boolean).join('.'));
    }
  };
  visit(errors, '');
  return result;
}

export function useWizardForm(
  owner: string,
  document: TriggerDocument | undefined,
  profiles: SelectedProfiles,
  count: number,
  recovery?: WizardValues,
  binding?: TriggerCreateBinding,
) {
  const [store] = useState(() => createDraftsStore(owner));
  const [newRoute] = useState(() => binding !== undefined || document === undefined);
  // The original server revision identifies the draft even while a retained
  // multi-operation save is still reconciling its response.
  const [scope, setScope] = useState(() =>
    newRoute
      ? newTriggerDraftScope
      : `trigger:${document?.id ?? 'new'}:${document?.draft_version ?? 0}`,
  );
  const [initial] = useState<WizardValues>(() => ({
    content: document?.draft ?? blankContent(),
    source: emptySourceDraft,
  }));
  const [restored] = useState(() => {
    if (recovery) return recovery;
    if (binding && binding.draftVersion !== document?.draft_version) return initial;
    return formDraftDefaults(store, scope, initial, parse);
  });
  const form = useForm<WizardValues>({
    defaultValues: initial,

    resolver: structuredResolver(parse, (values) => [
      ...contentIssues(0, values.content, profiles),
      ...contentIssues(2, values.content, profiles),
      ...sourceIssues(values.source, count),
    ]),
    shouldFocusError: false,
  });
  useEffect(() => {
    if (restored !== initial) form.reset(restored, { keepDefaultValues: true });
  }, [form, initial, restored]);
  const content = useWatch({ control: form.control, name: 'content' });
  const sourceDraft = useWatch({ control: form.control, name: 'source' });
  const draft = useFormDraft(form, scope, {
    store,
    select: ({ content, source }) => ({ content, source }),
    leaves: (target) => {
      const next = new URL(target.url, window.location.href);
      return (
        target.state === newTriggerIntent ||
        next.origin !== window.location.origin ||
        next.pathname !== window.location.pathname ||
        next.search !== window.location.search
      );
    },
  });
  const errors = messages(form.formState.errors.content);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      // Allow React's strict effects to remount before releasing the store.
      queueMicrotask(() => {
        if (!mounted.current) store.close();
      });
    };
  }, [store]);

  function validateCurrentStep(step: number) {
    const fields =
      step === 0
        ? (['content.target'] as const)
        : step === 1
          ? (['content.reuse'] as const)
          : step === 2
            ? (['content.presentation', 'content.first_message', 'content.quick_messages'] as const)
            : step === 3
              ? (['source'] as const)
              : [];
    return triggerFormStep(form, {
      fields,
      validate: (values) =>
        validationResult(
          values,
          step === 3
            ? sourceIssues(values.source, count)
            : contentIssues(step, values.content, profiles),
        ),
    });
  }

  function updateContent(update: SetStateAction<TriggerContent>) {
    const previous = form.getValues('content');
    const next = typeof update === 'function' ? update(previous) : update;
    const knownErrors = Object.keys(messages(form.formState.errors.content));
    const changed = (path: string) =>
      JSON.stringify(get(previous, path)) !== JSON.stringify(get(next, path));
    const quickMessagePath = (path: string) =>
      path === 'quick_messages' || path.startsWith('quick_messages.');
    const revalidateQuickMessages = changed('quick_messages') && knownErrors.some(quickMessagePath);
    const paths = knownErrors.filter(
      (path) => changed(path) && !(revalidateQuickMessages && quickMessagePath(path)),
    );
    if (revalidateQuickMessages) paths.push('quick_messages');
    const fields = paths.map((path) => `content.${path}` as FieldPath<WizardValues>);
    const unchangedServerErrors = revalidateQuickMessages
      ? knownErrors.flatMap((path) => {
          if (!quickMessagePath(path) || changed(path)) return [];
          const field = `content.${path}` as FieldPath<WizardValues>;
          const error = form.getFieldState(field, form.formState).error;
          return error?.type === 'server' ? [{ field, error }] : [];
        })
      : [];

    form.setValue('content', next, { shouldDirty: true });
    if (fields.length === 0) return;
    form.clearErrors(fields);
    // Quick-message names depend on sibling names and indexes can shift on removal.
    // Recompute that collection after it has been validated, keeping other errors intact.
    const issues = [...contentIssues(0, next, profiles), ...contentIssues(2, next, profiles)];
    setFormIssues(
      form,
      issues.filter(({ path }) => {
        const name = path.join('.');
        return fields.some((field) => name === field || name.startsWith(field + '.'));
      }),
    );
    for (const { field, error } of unchangedServerErrors) form.setError(field, error);
  }

  function resetSaved(document: TriggerDocument) {
    // Confirmed save navigation must observe the clean form synchronously.
    flushSync(() => {
      form.reset({ content: document.draft, source: emptySourceDraft });
      draft.clearDraft();
      if (!newRoute) setScope(`trigger:${document.id}:${document.draft_version}`);
    });
  }

  function discardDraft() {
    flushSync(() => {
      form.reset({ content: blankContent(), source: emptySourceDraft });
      draft.clearDraft();
    });
  }

  return {
    discardDraft,
    form,
    content,
    sourceDraft,
    errors,
    validateCurrentStep,
    updateContent,
    resetSaved,
    navigationPrompt: draft.navigationPrompt,
  };
}
