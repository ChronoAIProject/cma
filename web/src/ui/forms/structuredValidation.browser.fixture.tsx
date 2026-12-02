import { createRoot } from 'react-dom/client';
import { useState } from 'react';
import { useController, useForm, type Control } from 'react-hook-form';
import { Form } from '../Form';
import { FormField } from './FormField';
import { fieldState } from './fieldBinding';
import { Input } from '../Input';
import { startAppearance } from '../../theme/appearance';
import {
  structuredResolver,
  setFormIssues,
  triggerFormStep,
  type FormStep,
} from './structuredResolver';
import type { FormIssue } from './structuredValidation';
import type { Parser } from '../../api-client/schema';
import { triggerContent } from '../../api-client/trigger-authoring/types';
import { ChannelCreateRequestSchema } from '../../api-client/cmaeg/types/channels';
import {
  channelValues,
  triggerContentStep,
  triggerValues,
  channelIssues,
  triggerContentIssues,
} from './structuredValidation.fixture';
import '../../styles/tokens.css';
import '../../styles/design-platform.css';
import '../../styles/base.css';
import '../../trigger-publisher/Publisher.css';

type Values = Record<string, unknown>;

function Field({ name, control }: { name: string; control: Control<Values> }) {
  const { field, fieldState: state } = useController({ name, control });
  const value = String(field.value ?? '');
  const messages = state.error?.types
    ? Object.values(state.error.types)
        .flat()
        .filter((message): message is string => typeof message === 'string')
    : [state.error?.message].filter((message): message is string => typeof message === 'string');
  return (
    <FormField
      label={name}
      className="trigger-field"
      errorClassName="trigger-error"
      revision={value}
      state={fieldState(value, messages.join(' '))}
    >
      {(binding) => (
        <Input
          {...binding}
          name={field.name}
          value={value}
          ref={(element) => {
            binding.ref(element);
            field.ref(element);
          }}
          onBlur={(event) => {
            binding.onBlur(event);
            field.onBlur();
          }}
          onChange={(event) => field.onChange(event.target.value)}
        />
      )}
    </FormField>
  );
}

function Example({
  label,
  initial,
  parse,
  collectIssues,
  names,
  step,
}: {
  label: string;
  initial: Values;
  parse: Parser<Values>;
  collectIssues: (values: Values) => readonly FormIssue[];
  names: readonly string[];
  step?: FormStep<Values>;
}) {
  const form = useForm<Values>({
    defaultValues: initial,
    resolver: structuredResolver(parse, collectIssues),
    criteriaMode: 'all',
    shouldFocusError: false,
  });
  const [result, setResult] = useState('');
  const { submitCount, isSubmitSuccessful } = form.formState;
  return (
    <Form
      invalidSubmit={isSubmitSuccessful ? undefined : submitCount}
      aria-label={label}
      noValidate
      onSubmit={form.handleSubmit(
        () => setResult('Submitted'),
        () => setResult('Invalid'),
      )}
      style={{ padding: 16, maxWidth: 520, display: 'grid', gap: 8 }}
    >
      {names.map((name) => (
        <Field key={name} name={name} control={form.control} />
      ))}
      <button type="button" onClick={() => form.setValue(names[0]!, false)}>
        Invalidate nested field
      </button>
      <button type="button" onClick={() => form.setValue(names[2]!, 0)}>
        Invalidate second row
      </button>
      {step && (
        <>
          <button type="button" onClick={() => form.setValue('first_message', false)}>
            Invalidate later field
          </button>
          <button type="button" onClick={() => form.setValue('target', null)}>
            Invalidate other step
          </button>
          <button
            type="button"
            onClick={() =>
              void form.trigger('first_message').then((valid) => setResult(String(valid)))
            }
          >
            Validate later field
          </button>
          <button
            type="button"
            onClick={() => setResult(triggerFormStep(form, step) ? 'Step valid' : 'Step invalid')}
          >
            Validate step
          </button>
        </>
      )}
      <button
        type="button"
        onClick={() =>
          setFormIssues(form, [
            {
              path: names[2]!.split('.').map((part) => (/^\d+$/.test(part) ? Number(part) : part)),
              code: 'server',
              message: 'Choose another value.',
            },
          ])
        }
      >
        Apply server error
      </button>
      <button type="submit">Validate</button>
      <output aria-label="Result">{result}</output>
    </Form>
  );
}
startAppearance();
const container = document.getElementById('root');
if (!container) throw new Error('Fixture root unavailable.');
createRoot(container).render(
  <>
    <Example
      label="Trigger"
      initial={triggerValues()}
      parse={triggerContent}
      collectIssues={triggerContentIssues}
      names={[
        'presentation.title',
        'quick_messages.0.text',
        'quick_messages.1.text',
        'first_message',
      ]}
      step={triggerContentStep}
    />
    <Example
      label="Channel"
      initial={channelValues()}
      parse={ChannelCreateRequestSchema}
      collectIssues={channelIssues}
      names={['profile.model.model', 'sources.0.bot_id', 'sources.1.bot_id']}
    />
  </>,
);
