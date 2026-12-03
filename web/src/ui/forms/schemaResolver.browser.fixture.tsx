import { createRoot } from 'react-dom/client';
import { useState } from 'react';
import { useForm } from 'react-hook-form';
import type { Parser } from '../../api-client/schema';
import { triggerContent } from '../../api-client/trigger-authoring/types';
import { ChannelCreateRequestSchema } from '../../api-client/cmaeg/types/channels';
import { schemaResolver } from './schemaResolver';
import { channelValues, triggerValues } from './schemaResolver.fixture';

function Example({
  label,
  parse,
  initial,
  nested,
  first,
  second,
  array,
  later,
}: {
  label: string;
  parse: Parser<Record<string, unknown>>;
  initial: Record<string, unknown>;
  nested: string;
  first: string;
  second: string;
  array: string;
  later: string;
}) {
  const form = useForm<Record<string, unknown>>({
    defaultValues: initial,
    resolver: schemaResolver(parse),
  });
  const [result, setResult] = useState('');
  const error = (name: string) => form.getFieldState(name, form.formState).error?.message;
  return (
    <form
      aria-label={label}
      onSubmit={form.handleSubmit(
        () => setResult('Valid'),
        () => setResult('Invalid'),
      )}
    >
      {[nested, first, second, later].map((name) => (
        <label key={name}>
          {name}
          <input {...form.register(name)} aria-invalid={Boolean(error(name))} />
        </label>
      ))}
      <button type="button" onClick={() => form.setValue(nested, 7)}>
        Invalidate nested field
      </button>
      <button type="button" onClick={() => form.setValue(second, 7)}>
        Invalidate second row
      </button>
      <button type="button" onClick={() => form.setValue(later, false)}>
        Invalidate later field
      </button>
      <button
        type="button"
        onClick={() => void form.trigger(later).then((valid) => setResult(String(valid)))}
      >
        Validate later field
      </button>
      <button type="submit">Validate</button>
      <output aria-label="Nested error">{error(nested)}</output>
      <output aria-label="Second row error">{error(second)}</output>
      <output aria-label="Array error">{error(`${array}.root`)}</output>
      <output aria-label="Result">{result}</output>
    </form>
  );
}

const container = document.getElementById('root');
if (!container) throw new Error('Fixture root unavailable.');
createRoot(container).render(
  <>
    <Example
      label="Trigger"
      parse={triggerContent}
      initial={triggerValues()}
      nested="presentation.title"
      first="quick_messages.0.text"
      second="quick_messages.1.text"
      array="quick_messages"
      later="first_message"
    />
    <Example
      label="Channel"
      parse={ChannelCreateRequestSchema}
      initial={channelValues()}
      nested="profile.model.model"
      first="sources.0.bot_id"
      second="sources.1.bot_id"
      array="sources"
      later="reply.auto_final"
    />
  </>,
);
