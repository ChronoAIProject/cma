import { useEffect, useRef, useState } from 'react';
import { useForm, useWatch } from 'react-hook-form';
import type { Channel } from '../channelTypes';
import { fieldPointer, formWireFields, reconcileEntities, valueAt } from './fieldRegistry';
import {
  channelDraft,
  newChannelDraft,
  object,
  records,
  routingProjection,
  selectedDraft,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import { nodeCredentials } from './contracts/credentials';
import { initialRouting } from './contracts/routing';
import type { NewChannelDraft } from '../channelForm/newChannelDraft';

import { canonical } from './contracts/sources';
import type { ChannelFormValues, EntityPaths, StudioIssue } from './types';
export function useStudioForm(
  channel: Channel | undefined,
  owner: string,
  restored?: NewChannelDraft,
) {
  const [issues, setIssues] = useState<readonly StudioIssue[]>([]);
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
  const { isDirty, defaultValues } = form.formState;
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
    setIssues(retained);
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
    setIssues([]);
  }
  const errors = new Map<string, string>();
  const resolved = issues.map(({ field, message }) => ({
    path: field && fieldPointer(field, entities()),
    message,
  }));
  for (const { path, message } of resolved) {
    if (path && !errors.has(path)) errors.set(path, message);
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
    reportStudioIssues: setIssues,
    issueSummary: resolved[0],
    entities,
    revision: () => revision.current,
  };
}
