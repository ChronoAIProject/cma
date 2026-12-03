import { useState } from 'react';
import { useForm, type UseFormRegisterReturn } from 'react-hook-form';
import { ProtocolError } from '../../api-client/errors';
import { object, record, text } from '../../api-client/schema';
import { requestNavigation } from '../../routing/navigationGuard';
import { createDraftsStore } from '../../state/drafts';
import { Button } from '../Button';
import { Form } from '../Form';
import { FormField } from './FormField';
import { fieldState } from './fieldBinding';
import { structuredResolver } from './structuredResolver';
import { checkSchema, type FormIssue } from './structuredValidation';
import { formDraftDefaults, useFormDraft } from './useFormDraft';

const initial = { name: '', summary: '', privateValue: '' };

function required(value: unknown) {
  const result = text(value).trim();
  if (!result) throw new ProtocolError('expected a nonempty string');
  return result;
}

const parse = object({ name: required, summary: required });
const resolver = structuredResolver<typeof initial, ReturnType<typeof parse>>(parse, (values) => {
  const issues: FormIssue[] = [];
  checkSchema(issues, ['name'], required, values.name);
  checkSchema(issues, ['summary'], required, values.summary);
  return issues;
});

function FormInput({
  label,
  registration,
  error,
  type,
}: {
  readonly label: string;
  readonly registration: UseFormRegisterReturn;
  readonly error?: string;
  readonly type?: string;
}) {
  return (
    <FormField label={label} revision={0} state={fieldState(0, error)}>
      {(binding) => (
        <input
          {...registration}
          {...binding}
          ref={(element) => {
            registration.ref(element);
            binding.ref(element);
          }}
          onBlur={(event) => {
            void registration.onBlur(event);
            binding.onBlur(event);
          }}
          type={type}
        />
      )}
    </FormField>
  );
}

export function FoundationExample({
  store,
  debounceMs,
  scope = 'example-form',
}: {
  readonly store: ReturnType<typeof createDraftsStore>;
  readonly debounceMs?: number;
  readonly scope?: string;
}) {
  const [defaults] = useState(() =>
    formDraftDefaults(store, scope, initial, (value) => {
      const saved = record(value);
      return { name: text(saved.name), summary: text(saved.summary) };
    }),
  );
  const form = useForm({ defaultValues: defaults, resolver, shouldFocusError: false });
  const { errors, isSubmitSuccessful, submitCount } = form.formState;
  const { clearDraft, navigationPrompt } = useFormDraft(form, scope, {
    store,
    debounceMs,
    select: ({ name, summary }) => ({ name, summary }),
  });
  const [status, setStatus] = useState('');
  return (
    <>
      <Form
        aria-label="Example form"
        noValidate
        onSubmit={form.handleSubmit((value) => {
          form.reset({ ...value, privateValue: '' });
          clearDraft();
          setStatus('Submitted');
        })}
        invalidSubmit={isSubmitSuccessful ? undefined : submitCount}
      >
        <FormInput label="Name" registration={form.register('name')} error={errors.name?.message} />
        <FormInput
          label="Summary"
          registration={form.register('summary')}
          error={errors.summary?.message}
        />
        <FormInput
          label="Private value"
          registration={form.register('privateValue')}
          type="password"
        />
        <Button type="submit">Save</Button>
      </Form>
      <Button
        onClick={() => {
          form.reset(initial);
          clearDraft();
        }}
      >
        Discard
      </Button>
      <Button
        onClick={() =>
          requestNavigation({ url: '/elsewhere', state: null }, () => setStatus('Navigated'))
        }
      >
        Navigate
      </Button>
      <output>{status}</output>
      {navigationPrompt}
    </>
  );
}
