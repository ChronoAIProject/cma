import { CONCURRENCY_LIMITS, type PlatformSettings } from '@cma/client';

export const MAX_SANDBOX_LIMIT = 65_535;
export const MAX_U32_LIMIT = 4_294_967_295;
export const MIN_PAUSE_AFTER_SECONDS = 60;
export const MAX_PAUSE_AFTER_SECONDS = 86_400;

interface ScalarField {
  readonly id: string;
  readonly label: string;
  readonly inputLabel?: string;
  readonly description: string;
  readonly category: 'sandbox-limits' | 'feature-switches' | 'service-configuration';
  readonly path: readonly [group: string, field: string];
}

export type ScalarDefinition = ScalarField &
  (
    | { readonly type: 'boolean'; readonly on?: string; readonly off?: string }
    | {
        readonly type: 'integer';
        readonly minimum: number;
        readonly maximum: number;
        readonly unit?: string;
      }
  );

// The scalar fields supported by the existing revisioned settings contract.
export const scalarDefinitions = [
  {
    id: 'ordinary_relay_requests',
    label: 'Ordinary relay requests per Agent Manager',
    description: 'Maximum ordinary relay requests an Agent Manager can serve concurrently.',
    category: 'service-configuration',
    path: ['concurrency', 'ordinary_relay_requests'],
    type: 'integer',
    minimum: 1,
    maximum: CONCURRENCY_LIMITS.ordinary_relay_requests,
  },
  {
    id: 'file_preview_concurrency',
    label: 'Small file previews per Agent Manager',
    description: 'Maximum concurrent file previews of up to 1,024 bytes per Agent Manager.',
    category: 'service-configuration',
    path: ['concurrency', 'file_preview_concurrency'],
    type: 'integer',
    minimum: 1,
    maximum: CONCURRENCY_LIMITS.file_preview_concurrency,
  },
  {
    id: 'auto_pause',
    label: 'Automatic pause',
    inputLabel: 'Enable auto pause',
    description: 'Pauses eligible Sandboxes after their Agents are idle.',
    category: 'sandbox-limits',
    path: ['inactivity', 'auto_pause_enabled'],
    type: 'boolean',
  },
  {
    id: 'idle_threshold',
    label: 'Idle threshold',
    inputLabel: 'Pause after (seconds)',
    description: 'Time a Sandbox must remain idle before it can be paused.',
    category: 'sandbox-limits',
    path: ['inactivity', 'pause_after_seconds'],
    type: 'integer',
    minimum: MIN_PAUSE_AFTER_SECONDS,
    maximum: MAX_PAUSE_AFTER_SECONDS,
    unit: 'seconds',
  },
  {
    id: 'measured_usage',
    label: 'Measured usage',
    inputLabel: 'Show measured usage',
    description: 'Shows measured CPU, memory and disk alongside allocated resources.',
    category: 'feature-switches',
    path: ['usage_reporting', 'measured_visible'],
    type: 'boolean',
    on: 'Shown',
    off: 'Hidden',
  },
  {
    id: 'agent_log_retention',
    label: 'Agent log retention',
    inputLabel: 'Agent log retention (days)',
    description: 'Number of days the platform retains Agent logs.',
    category: 'service-configuration',
    path: ['retention', 'agent_log_days'],
    type: 'integer',
    minimum: 0,
    maximum: MAX_U32_LIMIT,
    unit: 'days',
  },
  {
    id: 'sandboxes_per_user',
    label: 'Sandboxes per user',
    description: 'Maximum number of Sandboxes per user.',
    category: 'sandbox-limits',
    path: ['limits', 'max_sandboxes_per_user'],
    type: 'integer',
    minimum: 0,
    maximum: MAX_SANDBOX_LIMIT,
  },
  {
    id: 'visitor_sandboxes',
    label: 'Visitor Sandboxes',
    description: 'Maximum number of Sandboxes per visitor.',
    category: 'sandbox-limits',
    path: ['limits', 'visitor_max_sandboxes'],
    type: 'integer',
    minimum: 0,
    maximum: MAX_SANDBOX_LIMIT,
  },
  {
    id: 'visitor_launches',
    label: 'Visitor launches per day',
    description: 'Maximum daily Trigger launches per visitor.',
    category: 'sandbox-limits',
    path: ['limits', 'visitor_max_launches_per_day'],
    type: 'integer',
    minimum: 0,
    maximum: MAX_U32_LIMIT,
  },
  {
    id: 'triggers_enabled',
    label: 'Triggers',
    inputLabel: 'Triggers enabled',
    description: 'Controls whether visitors can use CMA Triggers.',
    category: 'feature-switches',
    path: ['triggers', 'enabled'],
    type: 'boolean',
  },
  {
    id: 'trigger_orchestration',
    label: 'Trigger orchestration',
    inputLabel: 'Orchestration paused',
    description: 'Controls whether admission processing is paused.',
    category: 'feature-switches',
    path: ['triggers', 'orchestration_paused'],
    type: 'boolean',
    on: 'Paused',
    off: 'Running',
  },
] as const satisfies readonly ScalarDefinition[];

function groupValues(settings: PlatformSettings, group: string) {
  return settings[group] as Record<string, unknown> | undefined;
}

export function supportsSetting(id: string, settings?: PlatformSettings) {
  const field = scalarDefinitions.find((definition) => definition.id === id);
  return (
    field?.path[0] !== 'concurrency' ||
    (settings !== undefined && scalarValue(settings, field) !== undefined)
  );
}

export function scalarValue(settings: PlatformSettings, { path: [group, key] }: ScalarDefinition) {
  return groupValues(settings, group)?.[key];
}

export function setScalar(
  settings: PlatformSettings,
  { path: [group, key] }: ScalarDefinition,
  value: number | boolean | null,
) {
  return { ...settings, [group]: { ...groupValues(settings, group), [key]: value } };
}

export function restoreScalar(
  settings: PlatformSettings,
  base: PlatformSettings,
  { path: [group, key] }: ScalarDefinition,
): PlatformSettings {
  const result = { ...settings };
  const original = groupValues(base, group);
  const values = { ...groupValues(settings, group) };
  if (original && Object.hasOwn(original, key)) values[key] = original[key];
  else delete values[key];
  if (!original && !Object.keys(values).length) delete result[group];
  else result[group] = values;
  return result;
}

export type StartupLimits = Readonly<Record<string, number | undefined>>;
export function scalarDisplay(
  settings: PlatformSettings,
  definition: ScalarDefinition,
  defaults?: StartupLimits,
) {
  const value = scalarValue(settings, definition);
  if (definition.type === 'boolean')
    return value === true ? (definition.on ?? 'Enabled') : (definition.off ?? 'Disabled');
  if (value === null && definition.path[0] === 'concurrency') {
    const inherited = defaults?.[definition.path[1]];
    return inherited === undefined ? 'Startup default' : inherited + ' (startup default)';
  }
  if (typeof value !== 'number') return 'Unavailable';
  return definition.unit ? value + ' ' + definition.unit : value;
}
