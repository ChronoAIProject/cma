import { useEffect, useState } from 'react';
import { useForm, useWatch } from 'react-hook-form';
import { setFormIssues } from '../../ui/forms/structuredResolver';
import type { FormIssue } from '../../ui/forms/structuredValidation';
import type { Channel } from '../channelTypes';
import { fieldError } from './fieldErrors';
import { channelDraft, newChannelDraft, object, type Fields } from './model';
import { initialRouting } from './RoutingFields';
import type { NewChannelDraft } from './newChannelDraft';

export type ChannelFormValues = {
  draft: Fields;
  routing: Fields;
  credentials: Fields;
};

export function channelFormPath(pointer: string) {
  const parts = pointer
    .split('/')
    .slice(1)
    .map((part) => (/^\d+$/.test(part) ? Number(part) : part));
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
  const [initialRestored] = useState(restored);
  const form = useForm<ChannelFormValues>({
    defaultValues: {
      draft: channel ? channelDraft(channel) : newChannelDraft(owner),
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
    if (initialRestored)
      form.reset(
        { ...form.getValues(), draft: initialRestored.fields },
        { keepDefaultValues: true },
      );
  }, [form, initialRestored]);
  function edit(field: keyof ChannelFormValues, value: Fields) {
    form.setValue(field, value, { shouldDirty: true });
  }
  function confirm(project: (values: ChannelFormValues) => ChannelFormValues, wholeForm: boolean) {
    const values = project(form.getValues());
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
  function reportIssues(messages: readonly string[]) {
    form.clearErrors();
    setFormIssues(form, messages.map(channelIssue));
  }
  return { form, draft, routing, credentials, errors, isDirty, edit, confirm, reportIssues };
}
