import { object, platformSettings, type PlatformSettings } from '@cma/client';
import { structuredResolver } from '../ui/forms/structuredResolver';
import { budgetChanged, reviewSpendBudget } from './spendBudget';

export const MAX_SANDBOX_LIMIT = 65_535;
export const MAX_U32_LIMIT = 4_294_967_295;
export const MIN_PAUSE_AFTER_SECONDS = 60;
export const MAX_PAUSE_AFTER_SECONDS = 86_400;

export function validateIdleThreshold(seconds: number): string | undefined {
  if (!Number.isInteger(seconds))
    return 'Idle threshold must be a whole number between 60 seconds and 24 hours.';
  if (seconds < MIN_PAUSE_AFTER_SECONDS)
    return 'Idle threshold must be at least 60 seconds (1 minute).';
  if (seconds > MAX_PAUSE_AFTER_SECONDS)
    return 'Idle threshold must be at most 24 hours (86400 seconds).';
  return undefined;
}

export function validateSettingsNumericFields(
  settings: PlatformSettings,
): Readonly<Record<string, string>> {
  const errors: Record<string, string> = {};
  const check = (path: string, value: number, min: number, max: number) => {
    if (!Number.isInteger(value) || value < min || value > max)
      errors[path] = `Enter a whole number from ${min} to ${max}.`;
  };
  if (settings.inactivity.auto_pause_enabled === true) {
    const thresholdError = validateIdleThreshold(settings.inactivity.pause_after_seconds);
    if (thresholdError !== undefined) errors['inactivity.pause_after_seconds'] = thresholdError;
  } else {
    check(
      'inactivity.pause_after_seconds',
      settings.inactivity.pause_after_seconds,
      MIN_PAUSE_AFTER_SECONDS,
      MAX_PAUSE_AFTER_SECONDS,
    );
  }
  check('retention.agent_log_days', settings.retention.agent_log_days, 0, MAX_U32_LIMIT);
  check(
    'limits.max_sandboxes_per_user',
    settings.limits.max_sandboxes_per_user,
    0,
    MAX_SANDBOX_LIMIT,
  );
  check(
    'limits.visitor_max_sandboxes',
    settings.limits.visitor_max_sandboxes,
    0,
    MAX_SANDBOX_LIMIT,
  );
  check(
    'limits.visitor_max_launches_per_day',
    settings.limits.visitor_max_launches_per_day,
    0,
    MAX_U32_LIMIT,
  );
  return errors;
}

export const settingsResolver = structuredResolver(
  object({ settings: platformSettings }),
  ({ settings }: { settings: PlatformSettings }) =>
    Object.entries(validateSettingsNumericFields(settings)).map(([path, message]) => ({
      path: ['settings', ...path.split('.')],
      code: 'range',
      message,
    })),
);

export const SETTING_FIELD_PATHS: Readonly<Record<string, string>> = {
  auto_pause: 'inactivity.auto_pause_enabled',
  idle_threshold: 'inactivity.pause_after_seconds',
  measured_usage: 'usage_reporting.measured_visible',
  agent_log_retention: 'retention.agent_log_days',
  sandboxes_per_user: 'limits.max_sandboxes_per_user',
  visitor_sandboxes: 'limits.visitor_max_sandboxes',
  visitor_launches: 'limits.visitor_max_launches_per_day',
  triggers_enabled: 'triggers.enabled',
  trigger_orchestration: 'triggers.orchestration_paused',
};

export function revertSettingDraft(
  base: PlatformSettings,
  draft: PlatformSettings,
  settingId: string,
): PlatformSettings {
  switch (settingId) {
    case 'auto_pause': {
      const inactivity = { ...draft.inactivity };
      if (Object.hasOwn(base.inactivity, 'auto_pause_enabled')) {
        inactivity.auto_pause_enabled = base.inactivity.auto_pause_enabled;
      } else {
        delete inactivity.auto_pause_enabled;
      }
      return { ...draft, inactivity };
    }
    case 'idle_threshold':
      return {
        ...draft,
        inactivity: {
          ...draft.inactivity,
          pause_after_seconds: base.inactivity.pause_after_seconds,
        },
      };
    case 'measured_usage': {
      if (base.usage_reporting === undefined) {
        const next = { ...draft };
        delete next.usage_reporting;
        return next;
      }
      return {
        ...draft,
        usage_reporting: {
          ...base.usage_reporting,
          ...draft.usage_reporting,
          measured_visible: base.usage_reporting.measured_visible,
        },
      };
    }
    case 'agent_log_retention':
      return {
        ...draft,
        retention: { ...draft.retention, agent_log_days: base.retention.agent_log_days },
      };
    case 'sandboxes_per_user':
      return {
        ...draft,
        limits: { ...draft.limits, max_sandboxes_per_user: base.limits.max_sandboxes_per_user },
      };
    case 'visitor_sandboxes':
      return {
        ...draft,
        limits: { ...draft.limits, visitor_max_sandboxes: base.limits.visitor_max_sandboxes },
      };
    case 'visitor_launches':
      return {
        ...draft,
        limits: {
          ...draft.limits,
          visitor_max_launches_per_day: base.limits.visitor_max_launches_per_day,
        },
      };
    case 'triggers_enabled':
      return {
        ...draft,
        triggers: { ...draft.triggers, enabled: base.triggers.enabled },
      };
    case 'trigger_orchestration':
      return {
        ...draft,
        triggers: { ...draft.triggers, orchestration_paused: base.triggers.orchestration_paused },
      };
    default:
      return draft;
  }
}

// Rebase only fields this editor changed; newer server fields and unedited values win.
export function reviewSettingsDraft(
  base: PlatformSettings,
  draft: PlatformSettings,
  current: PlatformSettings,
): PlatformSettings {
  const merge = <T extends object>(
    before: T,
    edited: T,
    latest: T,
    keys: readonly (keyof T)[],
  ): T => {
    const result = { ...latest };
    for (const key of keys) if (edited[key] !== before[key]) result[key] = edited[key];
    return result;
  };
  const reference = (kind: 'sandbox_profile' | 'workspace_profile' | 'agent_profile') => {
    const before = base.defaults[kind];
    const edited = draft.defaults[kind];
    return edited.id !== before.id || edited.revision !== before.revision
      ? { ...current.defaults[kind], id: edited.id, revision: edited.revision }
      : current.defaults[kind];
  };
  return {
    ...current,
    ...(budgetChanged(base.model_budget, draft.model_budget)
      ? {
          model_budget: reviewSpendBudget(
            base.model_budget,
            draft.model_budget,
            current.model_budget,
          ),
        }
      : {}),
    defaults: {
      ...current.defaults,
      sandbox_profile: reference('sandbox_profile'),
      workspace_profile: reference('workspace_profile'),
      agent_profile: reference('agent_profile'),
    },
    inactivity: merge(base.inactivity, draft.inactivity, current.inactivity, [
      'auto_pause_enabled',
      'pause_after_seconds',
      'grace_started_at',
    ]),
    ...(draft.usage_reporting?.measured_visible !== base.usage_reporting?.measured_visible
      ? {
          usage_reporting: {
            ...current.usage_reporting,
            measured_visible: draft.usage_reporting?.measured_visible ?? false,
          },
        }
      : {}),
    retention: merge(base.retention, draft.retention, current.retention, ['agent_log_days']),
    limits: merge(base.limits, draft.limits, current.limits, [
      'max_sandboxes_per_user',
      'visitor_max_sandboxes',
      'visitor_max_launches_per_day',
    ]),
    triggers: merge(base.triggers, draft.triggers, current.triggers, [
      'enabled',
      'orchestration_paused',
    ]),
    marketplace: merge(base.marketplace, draft.marketplace, current.marketplace, ['enabled']),
  };
}
