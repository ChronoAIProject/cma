import { useFieldValidity } from './useFieldValidity';
import { useId, useLayoutEffect, useRef, type ReactNode } from 'react';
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
}: {
  path?: string;
  title: string;
  description?: string;
  children: ReactNode;
  navigation?: boolean;
}) {
  const validationPath = useValidationPath(path);
  const { id, ref, navigable, depth } = useConfigurationSection(title, navigation);
  return (
    <fieldset
      data-validation-path={validationPath}
      className="channel-form-section"
      id={id}
      ref={ref}
      tabIndex={navigable ? -1 : undefined}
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
  const removeButtons = useRef(new Map<number, HTMLButtonElement>());
  const addButton = useRef<HTMLButtonElement>(null);
  const removedIndex = useRef<number>(undefined);
  const atLimit = value.length >= max;
  useLayoutEffect(() => {
    if (removedIndex.current === undefined) return;
    // The next row takes over the removed row’s index once the draft is rendered.
    const neighbor = Math.min(removedIndex.current, value.length - 1);
    removedIndex.current = undefined;
    (removeButtons.current.get(neighbor) ?? addButton.current)?.focus();
  }, [value.length]);
  const serverError = useServerFieldError(useValidationPath(path));
  const error = validationMessage ?? serverError;
  return (
    <Section title={label} path={path}>
      {error ? (
        <p id={errorId} className="channel-field-error">
          {error}
        </p>
      ) : null}
      {value.map((item, index) => (
        <div className="channel-form-row" key={index}>
          <TextField
            path={path ? `${path}/${index}` : undefined}
            required={requiredItems}
            label={`${label} ${index + 1}`}
            value={item}
            maxLength={itemMaxLength}
            validationMessage={itemValidationMessage?.(item, index)}
            onChange={(next) => onChange(value.map((v, i) => (i === index ? next : v)))}
          />
          <Button
            ref={(element) => {
              if (element) removeButtons.current.set(index, element);
              else removeButtons.current.delete(index);
            }}
            onClick={() => {
              removedIndex.current = index;
              onChange(value.filter((_, i) => i !== index));
            }}
            aria-label={`Remove ${label} ${index + 1}`}
          >
            Remove
          </Button>
        </div>
      ))}
      <Button
        aria-describedby={error ? errorId : undefined}
        ref={addButton}
        aria-disabled={atLimit}
        onClick={() => {
          if (!atLimit) onChange([...value, '']);
        }}
      >
        Add {label}
      </Button>
    </Section>
  );
}
