import { useRef, useState } from 'react';
import { Button } from '../../ui/Button';
import { usePresenceExiting } from '../../ui/Presence';
import { useEditableList } from '../../ui/focus/useEditableList';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { Choice, NumberField, Section, TextField, Toggle } from './FieldControls';
import { object, without } from '../channelForm/model';
const noItems: readonly unknown[] = [];
const kind = (v: unknown) =>
  v === null ? 'null' : Array.isArray(v) ? 'list' : typeof v === 'object' ? 'object' : typeof v;
function empty(type: string): unknown {
  const values: Record<string, unknown> = {
    string: '',
    number: 0,
    boolean: false,
    object: {},
    list: [],
    null: null,
  };
  return values[type] ?? null;
}
/** Typed arbitrary values, for schema and provider environment extensions only. */
export function ProfileEnvironment({
  label,
  value,
  onChange,
  depth = 0,
}: {
  label: string;
  value: unknown;
  onChange: (v: unknown) => void;
  depth?: number;
}) {
  const [newKey, setNewKey] = useState('');
  const [newType, setNewType] = useState('string');
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const items: readonly unknown[] = Array.isArray(value) ? value : noItems;
  // The channel form clones JSON values when applying edits.
  const list = useEditableList(
    items,
    onChange,
    (left, right) => JSON.stringify(left) === JSON.stringify(right),
  );
  const type = kind(value);
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: list.keys,
    fallbackRef: addButton,
    active: type === 'list' && !exiting,
  });
  if (depth > 12) return <p>{label}: nested value retained unchanged (too deep to edit here).</p>;
  if (type === 'object' || type === 'list') {
    const entries =
      type === 'list'
        ? items.map((item, index) => [list.keys[index]!, item] as const)
        : Object.entries(object(value));
    return (
      <Section key={list.scope} title={label} focusRootRef={type === 'list' ? rootRef : undefined}>
        {entries.map(([key, item], index) => (
          <div
            className="channel-value-field"
            key={key}
            ref={type === 'list' ? itemRef(key) : undefined}
          >
            <ProfileEnvironment
              label={type === 'list' ? `${label} ${index + 1}` : key}
              value={item}
              onChange={(next) =>
                type === 'list'
                  ? list.update(index, next)
                  : onChange({ ...object(value), [key]: next })
              }
              depth={depth + 1}
            />
            <Button
              variant="danger"
              size="sm"
              aria-label={`Remove ${label} ${type === 'list' ? index + 1 : key}`}
              onClick={() =>
                type === 'list' ? list.remove(index) : onChange(without(object(value), [key]))
              }
            >
              Remove {type === 'list' ? 'item' : 'field'}
            </Button>
          </div>
        ))}
        <div className="channel-form-row">
          {type === 'object' ? (
            <TextField label={`${label} field name`} value={newKey} onChange={setNewKey} />
          ) : null}
          <Choice
            label={`${label} value type`}
            value={newType}
            options={['string', 'number', 'boolean', 'object', 'list', 'null']}
            onChange={setNewType}
          />
          <Button
            variant="outline"
            size="sm"
            ref={addButton}
            disabled={type === 'object' && (!newKey.trim() || Object.hasOwn(object(value), newKey))}
            onClick={() => {
              if (type === 'list') list.add(empty(newType));
              else onChange({ ...object(value), [newKey]: empty(newType) });
              setNewKey('');
            }}
          >
            Add {type === 'list' ? 'item' : 'field'}
          </Button>
        </div>
      </Section>
    );
  }
  if (type === 'boolean') return <Toggle label={label} value={value} onChange={onChange} />;
  if (type === 'number')
    return (
      <NumberField
        label={label}
        value={value}
        onChange={onChange}
        min={-Number.MAX_VALUE}
        step="any"
      />
    );
  if (type === 'null') return <p>{label}: empty value</p>;
  return (
    <TextField
      label={label}
      value={value}
      onChange={onChange}
      multiline={typeof value === 'string' && value.includes('\n')}
    />
  );
}
