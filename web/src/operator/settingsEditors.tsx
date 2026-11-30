import type { ReactNode } from 'react';
import type { PlatformSettings } from '@cma/client';
import {
  MAX_PAUSE_AFTER_SECONDS,
  MAX_SANDBOX_LIMIT,
  MAX_U32_LIMIT,
  MIN_PAUSE_AFTER_SECONDS,
} from './settingsDraft';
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
): Readonly<Record<string, SettingEditor>> {
  const autoPause = draft.inactivity.auto_pause_enabled === true;
  const setThreshold = (pause_after_seconds: number) =>
    update({ ...draft, inactivity: { ...draft.inactivity, pause_after_seconds } });
  const limit = (
    label: string,
    field: keyof PlatformSettings['limits'],
    maximum = MAX_U32_LIMIT,
  ) => (
    <NumberField
      label={label}
      value={draft.limits[field]}
      maximum={maximum}
      disabled={disabled}
      error={fieldError('limits.' + field)}
      onChange={(value) => update({ ...draft, limits: { ...draft.limits, [field]: value } })}
    />
  );
  const scalar = (id: string, editor: ReactNode): SettingEditor => ({
    editor,
    showCancel: true,
    onCancel: () => onCancel(id),
  });
  return {
    auto_pause: scalar(
      'auto_pause',
      toggle('Enable auto pause', autoPause, disabled, (auto_pause_enabled) =>
        update({ ...draft, inactivity: { ...draft.inactivity, auto_pause_enabled } }),
      ),
    ),
    idle_threshold: scalar(
      'idle_threshold',
      autoPause ? (
        <IdleThresholdFields
          seconds={draft.inactivity.pause_after_seconds}
          disabled={disabled}
          error={fieldError('inactivity.pause_after_seconds')}
          onChange={setThreshold}
        />
      ) : (
        <NumberField
          label="Pause after (seconds)"
          value={draft.inactivity.pause_after_seconds}
          minimum={MIN_PAUSE_AFTER_SECONDS}
          maximum={MAX_PAUSE_AFTER_SECONDS}
          disabled={disabled}
          error={fieldError('inactivity.pause_after_seconds')}
          onChange={setThreshold}
        />
      ),
    ),
    measured_usage: scalar(
      'measured_usage',
      toggle(
        'Show measured usage',
        draft.usage_reporting?.measured_visible === true,
        disabled,
        (measured_visible) =>
          update({ ...draft, usage_reporting: { ...draft.usage_reporting, measured_visible } }),
      ),
    ),
    agent_log_retention: scalar(
      'agent_log_retention',
      <NumberField
        label="Agent log retention (days)"
        value={draft.retention.agent_log_days}
        error={fieldError('retention.agent_log_days')}
        disabled={disabled}
        onChange={(agent_log_days) =>
          update({ ...draft, retention: { ...draft.retention, agent_log_days } })
        }
      />,
    ),
    sandboxes_per_user: scalar(
      'sandboxes_per_user',
      limit('Sandboxes per user', 'max_sandboxes_per_user', MAX_SANDBOX_LIMIT),
    ),
    visitor_sandboxes: scalar(
      'visitor_sandboxes',
      limit('Visitor Sandboxes', 'visitor_max_sandboxes', MAX_SANDBOX_LIMIT),
    ),
    visitor_launches: scalar(
      'visitor_launches',
      limit('Visitor launches per day', 'visitor_max_launches_per_day'),
    ),
    triggers_enabled: scalar(
      'triggers_enabled',
      toggle('Triggers enabled', draft.triggers.enabled, disabled, (enabled) =>
        update({ ...draft, triggers: { ...draft.triggers, enabled } }),
      ),
    ),
    trigger_orchestration: scalar(
      'trigger_orchestration',
      toggle(
        'Orchestration paused',
        draft.triggers.orchestration_paused,
        disabled,
        (orchestration_paused) =>
          update({ ...draft, triggers: { ...draft.triggers, orchestration_paused } }),
      ),
    ),
  };
}
