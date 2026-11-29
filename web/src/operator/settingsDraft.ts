import type { PlatformSettings } from '@cma/client';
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
