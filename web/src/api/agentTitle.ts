import type { AgentDetail } from './types';

export const UNTITLED_TASK = 'Untitled task';

/** The same label is used by the header, document title and hierarchy. */
export function agentDisplayTitle(
  agent: Pick<AgentDetail, 'title' | 'ownerTitle' | 'runtimeMetadata'> & { readonly id?: string },
): string {
  const metadata = agent.runtimeMetadata;
  const ownerTitle = agent.ownerTitle?.trim();
  if (ownerTitle) return ownerTitle;
  const providerTitle =
    metadata?.descriptionSource === 'provider_title' ? metadata.description : undefined;
  for (const candidate of [agent.title, providerTitle]) {
    const title = boundedTitle(candidate);
    if (
      title &&
      title !== 'Untitled agent' &&
      title !== UNTITLED_TASK &&
      title !== agent.id &&
      title !== `Agent ${agent.id}`
    ) {
      return title;
    }
  }
  return UNTITLED_TASK;
}

function boundedTitle(value: string | undefined): string | undefined {
  return value === undefined
    ? undefined
    : Array.from(value.trim().split(/[\r\n]/, 1)[0] ?? '')
        .filter((character) => !/\p{Cc}/u.test(character))
        .slice(0, 64)
        .join('')
        .trim();
}
