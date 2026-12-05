import {
  cloudAmounts,
  ownerAmounts,
  platformAmounts,
  type OwnerBudget,
  type SpendBudget,
} from './spendBudget';
import { validDayTimezone } from './spendTimezone';
import { ownerDayTimezoneKey } from '../api-client/admin/settings';

export type SpendErrors = Record<string, string>;
type SpendEdit = string | { list: 'owners' | 'request_models'; removedIndex: number };
export type ChangeSpendBudget = (budget: SpendBudget, edit?: SpendEdit) => void;

export function updateSpendErrors(
  visible: SpendErrors,
  before: SpendBudget | undefined,
  after: SpendBudget,
  edit?: SpendEdit,
  ownerDayTimezones?: readonly string[],
): SpendErrors {
  const errors = validateSpendBudget(after, ownerDayTimezones);
  const editedField = typeof edit === 'string' ? edit : undefined;
  const previous =
    before && editedField ? validateSpendBudget(before, ownerDayTimezones) : undefined;
  return Object.fromEntries(
    Object.entries(errors).filter(([path, message]) => {
      if (typeof edit === 'object') {
        const [list, index, ...field] = path.split('.');
        if (list === edit.list && index !== undefined && Number(index) >= edit.removedIndex) {
          return Object.hasOwn(visible, [list, Number(index) + 1, ...field].join('.'));
        }
      }
      // Keep untouched blank fields quiet until submission. An edit can also
      // invalidate a related field, such as the end of the platform period.
      return (
        Object.hasOwn(visible, path) ||
        path === editedField ||
        (previous !== undefined && previous[path] !== message)
      );
    }),
  );
}

const safe = (value: unknown): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value);

function periodInstant(value: string): number | undefined {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/.test(value)) return undefined;
  const milliseconds = Date.parse(value);
  if (!Number.isFinite(milliseconds) || milliseconds < 0) return undefined;
  // Date.parse can roll invalid calendar dates forward. The API rejects them.
  const canonical = new Date(milliseconds).toISOString().replace('.000Z', 'Z');
  return canonical === value ? milliseconds : undefined;
}

export function validateSpendBudget(
  budget: SpendBudget,
  ownerDayTimezones?: readonly string[],
): SpendErrors {
  const errors: SpendErrors = {};
  const catalogue = ownerDayTimezones && new Set(ownerDayTimezones.map(ownerDayTimezoneKey));
  function integer(path: string, value: unknown, min = 1, max = Number.MAX_SAFE_INTEGER) {
    if (!safe(value) || value < min || value > max)
      errors[path] = `Enter a whole number from ${min} to ${max}, without decimals or exponents.`;
  }
  if (
    budget.enabled &&
    (!budget.platform || (!budget.default_policy && budget.owners.length === 0))
  )
    errors.enabled =
      'Enabling requires a complete platform policy and a default or explicit owner policy.';
  const platform = budget.platform;
  if (platform) {
    if (platform.cloud) {
      for (const key of Object.keys(cloudAmounts) as (keyof typeof cloudAmounts)[])
        integer(`platform.cloud.${key}`, platform.cloud[key]);
    }
    for (const key of Object.keys(platformAmounts) as (keyof typeof platformAmounts)[])
      integer(
        `platform.${key}`,
        platform[key],
        key === 'protected_reserve' || key === 'lag_allowance' ? 0 : 1,
        key.endsWith('_percent') ? 100 : Number.MAX_SAFE_INTEGER,
      );
    if (
      safe(platform.warning_percent) &&
      safe(platform.stop_percent) &&
      platform.warning_percent >= platform.stop_percent
    )
      errors['platform.warning_percent'] = 'Warning must be below the hard-stop percentage.';
    const {
      period_cap: cap,
      stop_percent: stop,
      protected_reserve: reserve,
      lag_allowance: lag,
    } = platform;
    if (
      [cap, stop, reserve, lag].every(safe) &&
      !Object.keys(errors).some((key) => key.startsWith('platform.'))
    ) {
      const threshold = (BigInt(cap) * BigInt(stop)) / 100n;
      if (BigInt(reserve) + BigInt(lag) >= threshold)
        errors['platform.protected_reserve'] =
          'Reserve plus lag allowance must be below the hard-stop threshold.';
    }
    const dateError = 'Enter a valid UTC timestamp in YYYY-MM-DDTHH:MM:SSZ format.';
    const start = periodInstant(platform.period_start);
    const end = periodInstant(platform.period_end);
    if (start === undefined) errors['platform.period_start'] = dateError;
    if (end === undefined) errors['platform.period_end'] = dateError;
    if (start !== undefined && end !== undefined && start >= end)
      errors['platform.period_end'] = 'Period end must be after period start.';
  }
  function ownerPolicy(policy: OwnerBudget, path: string) {
    for (const key of Object.keys(ownerAmounts) as (keyof typeof ownerAmounts)[])
      integer(
        `${path}.${key}`,
        policy[key],
        1,
        key === 'max_calls_per_turn'
          ? 4_294_967_295
          : key === 'usage_timeout_seconds'
            ? 300
            : Number.MAX_SAFE_INTEGER,
      );
    if (
      safe(policy.turn_limit) &&
      safe(policy.owner_day_limit) &&
      policy.turn_limit > policy.owner_day_limit
    )
      errors[`${path}.turn_limit`] = 'The turn cap must not exceed the daily cap.';
    if (
      safe(policy.max_unobserved_units) &&
      safe(policy.turn_limit) &&
      policy.max_unobserved_units >= policy.turn_limit
    )
      errors[`${path}.max_unobserved_units`] = 'Unobserved allowance must be below the turn cap.';
    if (!validDayTimezone(policy.day_timezone, catalogue))
      errors[`${path}.day_timezone`] = 'Enter a valid IANA timezone name.';
  }
  if (budget.default_policy) ownerPolicy(budget.default_policy, 'default_policy');
  if (budget.owners.length > 1024)
    errors.owners = 'The policy supports at most 1024 owner overrides.';
  const owners = new Set<string>();
  budget.owners.forEach((entry, index) => {
    const path = `owners.${index}`;
    if (!entry.owner.trim() || entry.owner.trim() !== entry.owner)
      errors[`${path}.owner`] = 'Enter an owner ID without surrounding whitespace.';
    else if (owners.has(entry.owner))
      errors[`${path}.owner`] = 'Each owner may have only one override.';
    owners.add(entry.owner);
    ownerPolicy(entry.policy, `${path}.policy`);
  });
  if ((budget.request_models?.length ?? 0) > 64)
    errors.request_models = 'The policy supports at most 64 request models.';
  const models = new Set<string>();
  budget.request_models?.forEach((entry, index) => {
    const path = `request_models.${index}`;
    if (
      !entry.model.trim() ||
      entry.model.trim() !== entry.model ||
      new TextEncoder().encode(entry.model).length > 128
    )
      errors[`${path}.model`] =
        'Enter a model name without surrounding whitespace, up to 128 UTF-8 bytes.';
    else if (models.has(entry.model)) errors[`${path}.model`] = 'Each model may appear only once.';
    models.add(entry.model);
    integer(`${path}.input_overhead_tokens`, entry.input_overhead_tokens, 1, 1_048_576);
  });
  return errors;
}
