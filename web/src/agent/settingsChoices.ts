import type { AgentModelOption, AgentSettingsView } from '../api/client';
import { effort, permission } from '../vocabulary/agentSettings';

type Effort = AgentSettingsView['reasoning_effort'];
const PROVIDER_DEFAULT = 'Provider default';

/**
 * Every effort level the settings contract accepts, in order.
 *
 * The model catalog reports no narrower set per model, so these are the
 * slider's stops for every model.
 */
const efforts = ['minimal', 'low', 'medium', 'high', 'x_high'] as const satisfies readonly Effort[];
export const EFFORT_STOPS = efforts.map((value) => ({ value, label: effort.label(value) }));
export const effortLabel = effort.label;
export const permissionLabel = permission.label;

function modelNames(models: readonly AgentModelOption[]): Map<string, string> {
  const names = models.map((model) => ({
    model,
    key: model.label.replace(/[()]/g, ' ').trim().replace(/\s+/g, ' ').toLowerCase(),
  }));
  const counts = new Map<string, number>();
  for (const { key } of names) counts.set(key, (counts.get(key) ?? 0) + 1);

  // The catalog ID distinguishes rows whose labels differ only by presentation.
  return new Map(
    names.map(({ model, key }) => [
      model.id,
      counts.get(key) === 1 ? model.label : `${model.label} · ${model.id}`,
    ]),
  );
}

/** The catalog's name for a model, disambiguated with its ID when needed. */
export function modelLabel(models: readonly AgentModelOption[], model: string): string {
  return model === '' ? PROVIDER_DEFAULT : (modelNames(models).get(model) ?? model);
}

/**
 * The model list's rows: the catalog, plus the current model when the
 * catalog no longer lists it, each unavailable row keeping its reason (§12.3).
 */
export function modelEntries(
  models: readonly AgentModelOption[],
  current: string,
  catalogReady: boolean,
) {
  const names = modelNames(models);
  return [
    ...(names.has(current)
      ? []
      : [
          {
            id: current,
            label: current === '' ? PROVIDER_DEFAULT : current,
            disabled: true,
            reason:
              current === ''
                ? 'The runtime chooses the model.'
                : catalogReady
                  ? 'Current model is not in the available catalog.'
                  : undefined,
          },
        ]),
    ...models.map((model) => ({
      id: model.id,
      label: names.get(model.id) ?? model.label,
      disabled: !model.available,
      reason: model.available ? undefined : 'This Agent cannot select this model yet.',
    })),
  ];
}
