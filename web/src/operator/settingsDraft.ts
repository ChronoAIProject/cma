import { object, platformSettings, type PlatformSettings } from '@cma/client';
import { structuredResolver } from '../ui/forms/structuredResolver';
import { budgetChanged, reviewSpendBudget, spendBudget, spendListConflict } from './spendBudget';

import {
  scalarDefinitions,
  restoreScalar,
  scalarValue,
  MIN_PAUSE_AFTER_SECONDS,
  MAX_PAUSE_AFTER_SECONDS,
} from './scalarSettings';

export {
  MAX_SANDBOX_LIMIT,
  MAX_U32_LIMIT,
  MIN_PAUSE_AFTER_SECONDS,
  MAX_PAUSE_AFTER_SECONDS,
} from './scalarSettings';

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
  for (const definition of scalarDefinitions) {
    if (definition.type === 'boolean') continue;
    const value = scalarValue(settings, definition);
    if (definition.path[0] === 'concurrency' && value == null) continue;
    const path = definition.path.join('.');
    if (definition.id === 'idle_threshold' && settings.inactivity.auto_pause_enabled) {
      const error = validateIdleThreshold(Number(value));
      if (error) errors[path] = error;
    } else if (
      typeof value !== 'number' ||
      !Number.isInteger(value) ||
      value < definition.minimum ||
      value > definition.maximum
    ) {
      errors[path] = `Enter a whole number from ${definition.minimum} to ${definition.maximum}.`;
    }
  }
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

export const SETTING_FIELD_PATHS: Readonly<Record<string, string>> = Object.fromEntries(
  scalarDefinitions.map(({ id, path }) => [id, path.join('.')]),
);

export function revertSettingDraft(
  base: PlatformSettings,
  draft: PlatformSettings,
  settingId: string,
) {
  const definition = scalarDefinitions.find(({ id }) => id === settingId);
  return definition ? restoreScalar(draft, base, definition) : draft;
}

export function settingsReviewIssues(
  base: PlatformSettings,
  draft: PlatformSettings,
  current?: PlatformSettings,
): string[] {
  const issues: string[] = [];
  if (!current) return issues;
  if (spendListConflict(base.model_budget, draft.model_budget, current.model_budget))
    issues.push(
      'Owner overrides or request models changed both here and on the server. Your draft remains visible. Load current values and reapply those list edits before saving.',
    );
  if (budgetChanged(base.model_budget, draft.model_budget) && !spendBudget(current.model_budget))
    issues.push(
      'The current server no longer exposes the spend-controls contract. Your draft is retained; load current values before saving other settings.',
    );
  if (
    scalarDefinitions.some(
      (field) =>
        field.path[0] === 'concurrency' &&
        scalarValue(base, field) !== scalarValue(draft, field) &&
        scalarValue(current, field) === undefined,
    )
  )
    issues.push(
      'The server no longer offers an edited concurrency limit. Load current values to continue.',
    );
  return issues;
}

// Rebase only fields this editor changed; newer server fields and unedited values win.
export function reviewSettingsDraft(
  base: PlatformSettings,
  draft: PlatformSettings,
  current: PlatformSettings,
): PlatformSettings {
  const reference = (kind: 'sandbox_profile' | 'workspace_profile' | 'agent_profile') => {
    const before = base.defaults[kind];
    const edited = draft.defaults[kind];
    return edited.id !== before.id || edited.revision !== before.revision
      ? { ...current.defaults[kind], id: edited.id, revision: edited.revision }
      : current.defaults[kind];
  };
  let reviewed: PlatformSettings = {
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
    inactivity:
      base.inactivity.grace_started_at === draft.inactivity.grace_started_at
        ? current.inactivity
        : { ...current.inactivity, grace_started_at: draft.inactivity.grace_started_at },
    marketplace:
      base.marketplace.enabled === draft.marketplace.enabled
        ? current.marketplace
        : { ...current.marketplace, enabled: draft.marketplace.enabled },
  };
  for (const definition of scalarDefinitions) {
    if (scalarValue(draft, definition) !== scalarValue(base, definition)) {
      reviewed = restoreScalar(reviewed, draft, definition);
    }
  }
  return reviewed;
}
