import type { ChannelListItem } from './ChannelEditor';

export function duplicateChannelLabels(channels: readonly ChannelListItem[]) {
  const idsByName = new Map<string, Set<string>>();
  for (const { definition, record_id } of channels) {
    const ids = idsByName.get(definition.name) ?? new Set<string>();
    ids.add(record_id);
    idsByName.set(definition.name, ids);
  }

  const labels = new Map<string, string>();
  for (const [name, group] of idsByName) {
    const ids = [...group];
    if (ids.length < 2) continue;
    // Use the order of the visible channels to distinguish otherwise identical titles.
    ids.forEach((id, index) => labels.set(id, `${name} · Channel ${index + 1}`));
  }
  return labels;
}
