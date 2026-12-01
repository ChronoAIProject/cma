import { useFieldValidity } from './useFieldValidity';
import { useCallback, useId, useRef, type ReactNode, type RefObject } from 'react';
import { usePresenceExiting } from '../../ui/Presence';
import { useEditableList } from '../../ui/focus/useEditableList';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { Picker } from '../../ui/Picker';
import { useServerFieldError, useValidationPath } from './ValidationPath';
import { text } from './model';
import '../NodeInspector.css';
import { ConfigurationDepth, useConfigurationSection } from '../ConfigurationSections';
export function Section({
  path,
  title,
  description,
  children,
  navigation,
  focusRootRef,
}: {
  path?: string;
  title: string;
  description?: string;
  children: ReactNode;
  navigation?: boolean;
  focusRootRef?: RefObject<HTMLFieldSetElement | null>;
}) {
  const validationPath = useValidationPath(path);
  const { id, ref, navigable, depth } = useConfigurationSection(title, navigation);
  const attach = useCallback(
    (element: HTMLFieldSetElement | null) => {
      ref.current = element;
      if (focusRootRef) focusRootRef.current = element;
    },
    [ref, focusRootRef],
  );
  return (
    <fieldset
      data-validation-path={validationPath}
      className="channel-form-section"
      id={id}
      ref={attach}
      tabIndex={navigable || focusRootRef ? -1 : undefined}
      data-config-section={navigable || undefined}
    >
      <legend>{title}</legend>
      {description ? <p className="channel-section-description">{description}</p> : null}
      <ConfigurationDepth value={depth}>{children}</ConfigurationDepth>
    </fieldset>
  );
}
export function TextField({
  path,
  label,
  value,
  onChange,
  readOnly,
  required,
  secret,
  multiline,
  hint,
  validationMessage,
  pattern,
  minLength,
  maxLength,
  type = 'text',
}: {
  path?: string;
  label: string;
  value: unknown;
  required?: boolean;
  secret?: boolean;
  multiline?: boolean;
  hint?: string;
  validationMessage?: string;
  pattern?: string;
  minLength?: number;
  maxLength?: number;
  type?: 'text' | 'url';
} & (
  { readOnly: true; onChange?: never } | { readOnly?: false; onChange: (value: string) => void }
)) {
  const validationPath = useValidationPath(path);
  const id = useId();
  const serverError = useServerFieldError(validationPath);
  const message = validationMessage ?? serverError;
  const ref = useFieldValidity(message);
  const description = [required ? 'Required.' : undefined, hint].filter(Boolean).join(' ');
  return (
    <div className="channel-value-field" data-validation-path={validationPath} ref={ref}>
      <label htmlFor={id}>{label}</label>
      {multiline ? (
        <textarea
          id={id}
          aria-describedby={
            [description ? `${id}-hint` : '', message ? `${id}-error` : '']
              .filter(Boolean)
              .join(' ') || undefined
          }
          aria-invalid={message ? true : undefined}
          value={text(value)}
          onChange={onChange ? (e) => onChange(e.target.value) : undefined}
          readOnly={readOnly}
          rows={3}
          minLength={minLength}
          maxLength={maxLength ?? 32768}
          required={required}
        />
      ) : (
        <Input
          id={id}
          aria-describedby={
            [description ? `${id}-hint` : '', message ? `${id}-error` : '']
              .filter(Boolean)
              .join(' ') || undefined
          }
          aria-invalid={message ? true : undefined}
          value={text(value)}
          onChange={onChange ? (e) => onChange(e.target.value) : undefined}
          readOnly={readOnly}
          pattern={pattern}
          minLength={minLength}
          maxLength={maxLength}
          type={secret ? 'password' : type}
          autoComplete={secret ? 'new-password' : 'off'}
          required={required}
        />
      )}
      {message ? (
        <p id={`${id}-error`} className="channel-field-error">
          {message}
        </p>
      ) : null}
      {description ? (
        <p id={`${id}-hint`} className="channel-field-hint">
          {description}
        </p>
      ) : null}
    </div>
  );
}
export function NumberField({
  path,
  label,
  value,
  onChange,
  min = 0,
  max,
  step = 1,
  hint,
  validationMessage,
}: {
  path?: string;
  label: string;
  value: unknown;
  onChange: (n: number) => void;
  min?: number;
  max?: number;
  step?: number | 'any';
  hint?: string;
  validationMessage?: string;
}) {
  const validationPath = useValidationPath(path);
  const id = useId();
  const serverError = useServerFieldError(validationPath);
  const message = validationMessage ?? serverError;
  const ref = useFieldValidity(message);
  return (
    <div className="channel-value-field" data-validation-path={validationPath} ref={ref}>
      <label htmlFor={id}>{label}</label>
      <Input
        id={id}
        type="number"
        aria-invalid={message ? true : undefined}
        aria-describedby={
          [hint ? `${id}-hint` : '', message ? `${id}-error` : ''].filter(Boolean).join(' ') ||
          undefined
        }
        value={typeof value === 'number' && Number.isFinite(value) ? value : ''}
        min={min}
        max={max}
        step={step}
        onChange={(e) => onChange(e.target.valueAsNumber)}
        required
      />
      {hint ? (
        <p id={`${id}-hint`} className="channel-field-hint">
          {hint}
        </p>
      ) : null}
      {message ? (
        <p id={`${id}-error`} className="channel-field-error">
          {message}
        </p>
      ) : null}
    </div>
  );
}
export function Choice({
  path,
  label,
  value,
  options,
  onChange,
  hint,
  validationMessage,
  describedBy,
  invalid,
}: {
  path?: string;
  label: string;
  value: unknown;
  options: readonly (string | { value: string; label: string; unavailable?: string })[];
  onChange: (v: string) => void;
  hint?: string;
  validationMessage?: string;
  describedBy?: string;
  invalid?: boolean;
}) {
  const validationPath = useValidationPath(path);
  const id = useId();
  const serverError = useServerFieldError(validationPath);
  const message = validationMessage ?? serverError;
  const entries = options.map((v) =>
    typeof v === 'string' ? { value: v, label: v.replaceAll('_', ' ') } : v,
  );
  const current = text(value);
  if (current && !entries.some((v) => v.value === current))
    entries.push({ value: current, label: current });
  const ariaDescribedBy =
    [hint ? `${id}-hint` : '', message ? `${id}-error` : '', describedBy ?? '']
      .filter(Boolean)
      .join(' ') || undefined;
  return (
    <div className="channel-value-field" data-validation-path={validationPath}>
      <label htmlFor={id}>{label}</label>
      <Picker
        id={id}
        label={label}
        value={current}
        options={entries}
        onChange={onChange}
        invalid={Boolean(message) || invalid}
        describedBy={ariaDescribedBy}
      />
      {message ? (
        <p id={`${id}-error`} className="channel-field-error">
          {message}
        </p>
      ) : null}
      {hint ? (
        <p id={`${id}-hint`} className="channel-field-hint">
          {hint}
        </p>
      ) : null}
    </div>
  );
}
export function Toggle({
  path,
  label,
  value,
  onChange,
  disabled,
  hint,
  invalid,
  describedBy,
}: {
  path?: string;
  label: string;
  value: unknown;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  hint?: string;
  invalid?: boolean;
  describedBy?: string;
}) {
  const validationPath = useValidationPath(path);
  return (
    <label className="channel-toggle-field" data-validation-path={validationPath}>
      <input
        type="checkbox"
        checked={value === true}
        disabled={disabled}
        aria-invalid={invalid || undefined}
        aria-describedby={describedBy}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span>
        <span>{label}</span>
        {hint ? <small>{hint}</small> : null}
      </span>
    </label>
  );
}
export function StringList({
  path,
  label,
  value,
  onChange,
  max = 64,
  requiredItems = false,
  validationMessage,
  itemValidationMessage,
  itemMaxLength,
}: {
  path?: string;
  label: string;
  value: readonly string[];
  onChange: (v: string[]) => void;
  max?: number;
  requiredItems?: boolean;
  validationMessage?: string;
  itemValidationMessage?: (item: string, index: number) => string | undefined;
  itemMaxLength?: number;
}) {
  const errorId = useId();
  const serverError = useServerFieldError(useValidationPath(path));
  const error = validationMessage ?? serverError;
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const list = useEditableList(value, onChange);
  const atLimit = value.length >= max;
  const { itemRef } = useFocusRecovery({
    rootRef,
    keys: list.keys,
    fallbackRef: addButton,
    active: !exiting,
  });
  return (
    <Section key={list.scope} title={label} path={path} focusRootRef={rootRef}>
      {error ? (
        <p id={errorId} className="channel-field-error">
          {error}
        </p>
      ) : null}
      {list.keys.map((key, index) => (
        <div className="channel-form-row" key={key} ref={itemRef(key)}>
          <TextField
            path={path ? `${path}/${index}` : undefined}
            required={requiredItems}
            label={`${label} ${index + 1}`}
            value={value[index] ?? ''}
            maxLength={itemMaxLength}
            validationMessage={itemValidationMessage?.(value[index] ?? '', index)}
            onChange={(next) => list.update(index, next)}
          />
          <Button onClick={() => list.remove(index)} aria-label={`Remove ${label} ${index + 1}`}>
            Remove
          </Button>
        </div>
      ))}
      <Button
        ref={addButton}
        aria-describedby={error ? errorId : undefined}
        aria-disabled={atLimit}
        onClick={() => {
          if (!atLimit) list.add('');
        }}
      >
        Add {label}
      </Button>
    </Section>
  );
}
