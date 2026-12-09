import { useEffect, useRef, useState } from 'react';
import { useForm, useWatch } from 'react-hook-form';
import { setFormIssues } from '../../ui/forms/structuredResolver';
import type { FormIssue } from '../../ui/forms/structuredValidation';
import type { Channel } from '../channelTypes';
import {
  fieldError,
  fieldPointer,
  formWireFields,
  issueMessage,
  pointerSegments,
  reconcileEntities,
  valueAt,
} from '../studio/fieldRegistry';
import {
  channelDraft,
  newChannelDraft,
  object,
  records,
  routingProjection,
  selectedDraft,
  type EditorSection,
  type Fields,
} from './model';
import { nodeCredentials } from '../studio/contracts/credentials';
import { initialRouting } from '../studio/contracts/routing';
import type { NewChannelDraft } from './newChannelDraft';

import { canonical } from '../studio/contracts/sources';
import type { ChannelFormValues, EntityPaths, StudioIssue } from '../studio/types';
export type { ChannelFormValues } from '../studio/types';

export function channelFormPath(pointer: string) {
  const parts = (pointerSegments(pointer) ?? []).map((part) =>
    /^(?:0|[1-9]\d*)$/.test(part) ? Number(part) : part,
  );
  return parts[0] === 'routing' || parts[0] === 'credentials' ? parts : ['draft', ...parts];
}

export function channelIssue(message: string): FormIssue {
  const parsed = fieldError(message);
  return {
    path: parsed.path ? channelFormPath(parsed.path) : [],
    code: 'channel',
    message: parsed.message,
  };
}

export function useChannelForm(
  channel: Channel | undefined,
  owner: string,
  restored?: NewChannelDraft,
) {
  const [issues, setIssues] = useState<readonly StudioIssue[]>([]);
  const [issueSummary, setIssueSummary] = useState<string>();
  const paths = useRef<EntityPaths>(undefined);
  const revision = useRef(0);
  const [initialRestored] = useState(restored);
  const form = useForm<ChannelFormValues>({
    defaultValues: {
      draft: channel ? channelDraft(channel) : { ...newChannelDraft(owner), sources: [] },
      routing: channel?.definition.routing ? object(channel.definition.routing) : initialRouting(),
      credentials: {},
    },
    shouldFocusError: false,
  });
  const draft = useWatch({ control: form.control, name: 'draft' });
  const routing = useWatch({ control: form.control, name: 'routing' });
  const credentials = useWatch({ control: form.control, name: 'credentials' });
  const { errors, isDirty, defaultValues } = form.formState;
  useEffect(() => {
    if (initialRestored) {
      const values = { ...form.getValues(), draft: initialRestored.fields };
      paths.current = reconcileEntities(values);
      form.reset(values, { keepDefaultValues: true });
    }
  }, [form, initialRestored]);
  function entities() {
    return (paths.current ??= reconcileEntities(form.getValues()));
  }
  function edit(field: keyof ChannelFormValues, value: Fields) {
    const previous = form.getValues();
    const before = entities();
    const next = { ...previous, [field]: value };
    const after = reconcileEntities(next, previous, before);
    const retained = issues.filter(({ field }) => {
      if (!field) return false;
      const oldPath = fieldPointer(field, before);
      const newPath = fieldPointer(field, after);
      if (!oldPath) return false;
      const prefix = fieldPointer({ ...field, field: '' }, before);
      if (!newPath)
        return prefix !== undefined && valueAt(formWireFields(next), prefix) === undefined;
      // Re-evaluate field and cross-field errors after edits. A pure move
      // keeps the same error attached to the same entity at its new path.
      return (
        oldPath !== newPath &&
        canonical(valueAt(formWireFields(previous), oldPath)) ===
          canonical(valueAt(formWireFields(next), newPath))
      );
    });
    paths.current = after;
    revision.current++;
    form.setValue(field, value, { shouldDirty: true });
    reportStudioIssues(retained);
  }
  function confirm(project: (values: ChannelFormValues) => ChannelFormValues, wholeForm: boolean) {
    const previous = form.getValues();
    const values = project(previous);
    paths.current = reconcileEntities(values, previous, entities());
    if (wholeForm) {
      form.reset(values);
      return;
    }
    // Each write confirms only one independently submitted section. Preserve
    // the dirty comparison for other drafts and credentials.
    form.reset(
      project({
        draft: object(defaultValues?.draft),
        routing: object(defaultValues?.routing),
        credentials: object(defaultValues?.credentials),
      }),
    );
    form.reset(values, { keepDefaultValues: true });
  }
  function discardScope(scope: 'channel' | 'routing', section: EditorSection) {
    const current = form.getValues();
    if (scope === 'routing') {
      edit('routing', routingProjection(current.routing, object(defaultValues?.routing), section));
    } else {
      const saved = object(defaultValues?.draft);
      const sourceMissing = section.kind === 'producer' && !records(saved.sources)[section.index];
      edit(
        'draft',
        sourceMissing
          ? {
              ...current.draft,
              sources: records(current.draft.sources).filter((_, index) => index !== section.index),
            }
          : selectedDraft(current.draft, saved, section),
      );
      const keys = Object.keys(nodeCredentials(current.credentials, section, current.draft));
      edit(
        'credentials',
        Object.fromEntries(
          Object.entries(current.credentials).filter(([key]) => !keys.includes(key)),
        ),
      );
    }
    reportStudioIssues([]);
  }
  function reportIssues(messages: readonly string[]) {
    form.clearErrors();
    setFormIssues(form, messages.map(channelIssue));
  }
  function reportStudioIssues(next: readonly StudioIssue[]) {
    setIssues(next);
    const messages = next.map((issue) => issueMessage(issue, entities()));
    setIssueSummary(messages[0]);
    reportIssues(messages);
  }
  return {
    form,
    draft,
    routing,
    credentials,
    errors,
    issues,
    isDirty,
    edit,
    confirm,
    discardScope,
    reportIssues,
    reportStudioIssues,
    issueSummary,
    entities,
    revision: () => revision.current,
  };
}
