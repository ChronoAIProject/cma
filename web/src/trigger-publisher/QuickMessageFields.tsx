import { Presence, usePresenceExiting } from '../ui/Presence';
import { useRef } from 'react';
import type { TriggerQuickMessage } from '@cma/client';
import { Button } from '../ui/Button';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { Input } from '../ui/Input';
import { useEditableList } from '../ui/focus/useEditableList';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { IconPlusOutline16, IconTrashOutline16 } from '../ui/icons';

export function QuickMessageFields({
  value,
  disabled,
  error,
  errors,
  onChange,
}: {
  readonly value: readonly TriggerQuickMessage[];
  readonly disabled: boolean;
  readonly error?: string;
  readonly errors?: Readonly<Record<string, string>>;
  readonly onChange: (value: readonly TriggerQuickMessage[]) => void;
}) {
  const rootRef = useRef<HTMLElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  // RHF copies controlled values; matching the proposed row contents retains
  // the editor keys and focus through that round trip.
  const list = useEditableList(
    value,
    onChange,
    (left, right) =>
      left.name === right.name &&
      left.description === right.description &&
      left.text === right.text,
  );
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: list.keys,
    fallbackRef: addButton,
    active: !exiting && !disabled,
  });
  const change = (index: number, field: keyof TriggerQuickMessage, text: string) => {
    const message = value[index];
    if (message) list.update(index, { ...message, [field]: text });
  };
  return (
    <section
      key={list.scope}
      ref={rootRef}
      tabIndex={-1}
      className="trigger-quick-messages"
      aria-label="Quick messages"
    >
      <h3>Quick messages</h3>
      {list.keys.map((key, index) => {
        const message = value[index];
        if (!message) return null;
        return (
          <fieldset
            key={key}
            ref={itemRef(key)}
            className="trigger-quick-message"
            disabled={disabled}
          >
            <legend>Quick message {index + 1}</legend>
            {(['name', 'description', 'text'] as const).map((field) => (
              <FormField
                key={field}
                id={`quick-message-${index}-${field}`}
                className="trigger-field"
                label={
                  field === 'name'
                    ? 'Name'
                    : field === 'description'
                      ? 'Description'
                      : 'Message text'
                }
                errorClassName="trigger-error"
                revision={message[field]}
                state={fieldState(message[field], errors?.[`quick_messages.${index}.${field}`])}
              >
                {(binding) =>
                  field === 'name' ? (
                    <Input
                      {...binding}
                      value={message[field]}
                      onChange={(event) => change(index, field, event.target.value)}
                    />
                  ) : (
                    <textarea
                      {...binding}
                      rows={field === 'text' ? 5 : 2}
                      value={message[field]}
                      onChange={(event) => change(index, field, event.target.value)}
                    />
                  )
                }
              </FormField>
            ))}
            <Button
              variant="ghost"
              size="sm"
              icon={<IconTrashOutline16 />}
              aria-label={`Remove quick message ${index + 1}`}
              title={`Remove quick message ${index + 1}`}
              onClick={() => list.remove(index)}
            />
          </fieldset>
        );
      })}
      <Presence>
        {error === undefined ? null : (
          <p className="trigger-error" role="alert">
            {error}
          </p>
        )}
      </Presence>
      <div className="trigger-inline-actions">
        <Button
          ref={addButton}
          variant="outline"
          size="sm"
          icon={<IconPlusOutline16 />}
          disabled={disabled || value.length >= 8}
          onClick={() => list.add({ name: '', description: '', text: '' })}
        >
          Add quick message
        </Button>
      </div>
    </section>
  );
}
