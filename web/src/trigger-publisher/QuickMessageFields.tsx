import { Presence, usePresenceExiting } from '../ui/Presence';
import { useRef } from 'react';
import type { TriggerQuickMessage } from '@cma/client';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { useEditableList } from '../ui/focus/useEditableList';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { IconPlusOutline16, IconTrashOutline16 } from '../ui/icons';

export function QuickMessageFields({
  value,
  disabled,
  error,
  onChange,
}: {
  readonly value: readonly TriggerQuickMessage[];
  readonly disabled: boolean;
  readonly error?: string;
  readonly onChange: (value: readonly TriggerQuickMessage[]) => void;
}) {
  const rootRef = useRef<HTMLElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const list = useEditableList(value, onChange);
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
              <div className="trigger-field" key={field}>
                <label htmlFor={`quick-message-${index}-${field}`}>
                  {field === 'name'
                    ? 'Name'
                    : field === 'description'
                      ? 'Description'
                      : 'Message text'}
                </label>
                {field === 'name' ? (
                  <Input
                    id={`quick-message-${index}-${field}`}
                    value={message[field]}
                    onChange={(event) => change(index, field, event.target.value)}
                  />
                ) : (
                  <textarea
                    id={`quick-message-${index}-${field}`}
                    rows={field === 'text' ? 5 : 2}
                    value={message[field]}
                    onChange={(event) => change(index, field, event.target.value)}
                  />
                )}
              </div>
            ))}
            <Button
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
      <Button
        ref={addButton}
        variant="outline"
        icon={<IconPlusOutline16 />}
        disabled={disabled || value.length >= 8}
        onClick={() => list.add({ name: '', description: '', text: '' })}
      >
        Add quick message
      </Button>
    </section>
  );
}
