import {
  useCallback,
  useId,
  useRef,
  type ReactNode,
  type RefCallback,
  type RefObject,
} from 'react';
import { usePresenceExiting } from '../../ui/Presence';
import { useEditableList } from '../../ui/focus/useEditableList';
import { useFocusRecovery } from '../../ui/focus/useFocusRecovery';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { FormField, type FormFieldProps } from '../../ui/forms/FormField';
import { fieldState } from '../../ui/forms/fieldBinding';
import { Picker } from '../../ui/Picker';
import { useServerFieldError, useValidationPath } from './FieldIssues';
import { text } from '../channelForm/model';
import './Inspector.css';
export function Section({
  path,
  title,
  'aria-label': accessibleName,
  description,
  children,
  focusTarget,
  focusRootRef,
  focusItemRef,
}: {
  path?: string;
  title: string;
  'aria-label'?: string;
  description?: string;
  children: ReactNode;
  focusTarget?: 'relay-routes';
  focusRootRef?: RefObject<HTMLFieldSetElement | null>;
  focusItemRef?: RefCallback<HTMLFieldSetElement>;
}) {
  const validationPath = useValidationPath(path);
  const attach = useCallback(
    (element: HTMLFieldSetElement | null) => {
      if (focusRootRef) focusRootRef.current = element;
      return focusItemRef?.(element);
    },
    [focusRootRef, focusItemRef],
  );
  return (
    <fieldset
      data-validation-path={validationPath}
      className="channel-form-section"
      aria-label={accessibleName}
      ref={attach}
      tabIndex={focusTarget || focusRootRef ? -1 : undefined}
      data-studio-focus={focusTarget}
    >
      <legend>{title}</legend>
      {description ? <p className="channel-section-description">{description}</p> : null}
      {children}
    </fieldset>
  );
}
type ControlFrame = Pick<
  FormFieldProps,
  'label' | 'hint' | 'revision' | 'children' | 'groupErrorId' | 'errorFirst'
> & {
  readonly path?: string;
  readonly message?: string;
};

function Control({ path, message, ...props }: ControlFrame) {
  const pointer = useValidationPath(path);
  const refusal = useServerFieldError(pointer);
  return (
    <FormField
      {...props}
      className="channel-value-field"
      hintClassName="channel-field-hint"
      errorClassName="channel-field-error"
      data-validation-path={pointer}
      state={fieldState(props.revision, message ?? refusal)}
    />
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
  textareaClassName,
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
  textareaClassName?: string;
  hint?: string;
  validationMessage?: string;
  pattern?: string;
  minLength?: number;
  maxLength?: number;
  type?: 'text' | 'url';
} & (
  { readOnly: true; onChange?: never } | { readOnly?: false; onChange: (value: string) => void }
)) {
  const revision = text(value);
  const description = [required ? 'Required.' : undefined, hint].filter(Boolean).join(' ');
  return (
    <Control
      path={path}
      message={validationMessage}
      label={label}
      hint={description}
      errorFirst
      revision={revision}
    >
      {(binding) =>
        multiline ? (
          <textarea
            {...binding}
            className={textareaClassName}
            value={revision}
            onChange={onChange ? (e) => onChange(e.target.value) : undefined}
            readOnly={readOnly}
            rows={3}
            minLength={minLength}
            maxLength={maxLength ?? 32768}
            required={required}
          />
        ) : (
          <Input
            {...binding}
            value={revision}
            onChange={onChange ? (e) => onChange(e.target.value) : undefined}
            readOnly={readOnly}
            pattern={pattern}
            minLength={minLength}
            maxLength={maxLength}
            type={secret ? 'password' : type}
            autoComplete={secret ? 'new-password' : 'off'}
            required={required}
          />
        )
      }
    </Control>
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
  const revision = typeof value === 'number' && Number.isFinite(value) ? value : '';
  return (
    <Control path={path} message={validationMessage} label={label} hint={hint} revision={revision}>
      {(binding) => (
        <Input
          {...binding}
          type="number"
          value={revision}
          min={min}
          max={max}
          step={step}
          onChange={(e) => onChange(e.target.valueAsNumber)}
          required
        />
      )}
    </Control>
  );
}
export function Choice({
  path,
  label,
  value,
  options,
  wrapOptionLabels,
  includeValueInName,
  onChange,
  hint,
  validationMessage,
  groupErrorId,
}: {
  path?: string;
  label: string;
  value: unknown;
  options: readonly (string | { value: string; label: string; unavailable?: string })[];
  wrapOptionLabels?: boolean;
  includeValueInName?: boolean;
  onChange: (v: string) => void;
  hint?: string;
  validationMessage?: string;
  groupErrorId?: string;
}) {
  const entries = options.map((v) =>
    typeof v === 'string' ? { value: v, label: v.replaceAll('_', ' ') } : v,
  );
  const current = text(value);
  if (current && !entries.some((v) => v.value === current))
    entries.push({ value: current, label: current });
  return (
    <Control
      path={path}
      message={validationMessage}
      label={label}
      hint={hint}
      revision={current}
      groupErrorId={groupErrorId}
      errorFirst
    >
      {(binding) => (
        <Picker
          field={binding}
          label={label}
          value={current}
          options={entries}
          wrapOptionLabels={wrapOptionLabels}
          includeValueInName={includeValueInName}
          onChange={onChange}
        />
      )}
    </Control>
  );
}
export function Toggle({
  path,
  label,
  value,
  onChange,
  disabled,
  hint,
  groupErrorId,
}: {
  path?: string;
  label: string;
  value: unknown;
  onChange: (v: boolean) => void;
  disabled?: boolean;
  hint?: string;
  groupErrorId?: string;
}) {
  const validationPath = useValidationPath(path);
  const checked = value === true;
  const revision = Number(checked);
  return (
    <FormField
      layout="checkbox"
      className="channel-toggle-field"
      data-validation-path={validationPath}
      label={label}
      hint={hint}
      revision={revision}
      state={fieldState(revision)}
      groupErrorId={groupErrorId}
    >
      {(binding) => (
        <input
          {...binding}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.target.checked)}
        />
      )}
    </FormField>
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
  select,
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
  select?: {
    options: (value: string, index: number) => NonNullable<Parameters<typeof Choice>[0]['options']>;
    next?: string;
    exhausted: string;
  };
}) {
  const errorId = useId();
  const serverError = useServerFieldError(useValidationPath(path));
  const error = validationMessage ?? serverError;
  const rootRef = useRef<HTMLFieldSetElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const exiting = usePresenceExiting();
  const list = useEditableList(value, onChange);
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
      {list.keys.map((key, index) => {
        const item = value[index] ?? '';
        const binding = {
          path: path ? `${path}/${index}` : undefined,
          label: `${label} ${index + 1}`,
          value: item,
          validationMessage: itemValidationMessage?.(item, index),
          onChange: (next: string) => list.update(index, next),
        };
        return (
          <div className="channel-form-row" key={key} ref={itemRef(key)}>
            {select ? (
              <Choice
                {...binding}
                options={select.options(item, index)}
                wrapOptionLabels
                groupErrorId={
                  error && (index >= max || (serverError && index === 0)) ? errorId : undefined
                }
              />
            ) : (
              <TextField {...binding} required={requiredItems} maxLength={itemMaxLength} />
            )}
            <Button
              variant="danger"
              size="sm"
              onClick={() => list.remove(index)}
              aria-label={`Remove ${binding.label}`}
            >
              Remove
            </Button>
          </div>
        );
      })}
      <Button
        variant="outline"
        size="sm"
        ref={addButton}
        aria-describedby={error ? errorId : undefined}
        disabled={value.length >= max || (select !== undefined && select.next === undefined)}
        onClick={() => list.add(select?.next ?? '')}
      >
        Add {label}
      </Button>
      {select && !select.next && value.length > 0 && value.length < max && (
        <p className="channel-field-hint">{select.exhausted}</p>
      )}
    </Section>
  );
}
