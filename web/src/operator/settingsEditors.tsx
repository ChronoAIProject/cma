import type { ReactNode } from 'react';
import type { PlatformSettings } from '@cma/client';
import {
  scalarDefinitions,
  scalarValue,
  setScalar,
  type ScalarDefinition,
  type StartupLimits,
} from './scalarSettings';
import { IdleThresholdFields, NumberField } from './SettingsFields';

function toggle(
  label: string,
  checked: boolean,
  disabled: boolean,
  onChange: (value: boolean) => void,
) {
  return (
    <label className="operator-switch">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}

export interface SettingEditor {
  readonly editor?: ReactNode;
  readonly readOnly?: string;
  readonly onCancel?: () => void;
  readonly showCancel?: boolean;
}

export function settingEditors(
  draft: PlatformSettings,
  disabled: boolean,
  fieldError: (path: string) => string | undefined,
  update: (draft: PlatformSettings) => void,
  onCancel: (settingId: string) => void,
  defaults?: StartupLimits,
): Readonly<Record<string, SettingEditor>> {
  const editors: Record<string, SettingEditor> = {};
  for (const definition of scalarDefinitions as readonly ScalarDefinition[]) {
    const value = scalarValue(draft, definition);
    const concurrency = definition.path[0] === 'concurrency';
    if (concurrency && value === undefined) continue;
    const label = definition.inputLabel ?? definition.label;
    const error = fieldError(definition.path.join('.'));
    const change = (next: boolean | number | null) => update(setScalar(draft, definition, next));
    let editor: ReactNode;
    if (definition.type === 'boolean') {
      editor = toggle(label, value === true, disabled, change);
    } else if (definition.id === 'idle_threshold' && draft.inactivity.auto_pause_enabled) {
      editor = (
        <IdleThresholdFields
          seconds={Number(value)}
          disabled={disabled}
          error={error}
          onChange={change}
        />
      );
    } else {
      editor = (
        <NumberField
          label={label}
          value={value === null ? (defaults?.[definition.path[1]] ?? Number.NaN) : Number(value)}
          minimum={definition.minimum}
          maximum={definition.maximum}
          disabled={disabled || (concurrency && value === null)}
          error={error}
          onChange={change}
        />
      );
    }
    if (concurrency) {
      editor = (
        <>
          {toggle('Use startup default', value === null, disabled, (inherit) =>
            change(inherit ? null : (defaults?.[definition.path[1]] ?? Number.NaN)),
          )}
          {editor}
        </>
      );
    }
    editors[definition.id] = { editor, showCancel: true, onCancel: () => onCancel(definition.id) };
  }
  return editors;
}
