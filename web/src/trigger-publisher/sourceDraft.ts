import type { TriggerDocument, TriggerPlacement } from '@cma/client';
import type { CommandOptions } from '../api/client';
import type { TriggerPublisherClient } from './client';

export type SourceDraft = Pick<TriggerPlacement, 'label' | 'source_url'>;
export type SourceError = { readonly field: keyof SourceDraft; readonly message: string };

export const emptySourceDraft: SourceDraft = { label: '', source_url: '' };

export function hasSourceDraft({ label, source_url }: SourceDraft): boolean {
  return label !== '' || source_url !== '';
}

export function activeSources(document?: TriggerDocument): readonly TriggerPlacement[] {
  return document?.placements.filter((placement) => placement.retired_at === undefined) ?? [];
}

export function validateSourceDraft(
  { label, source_url: source }: SourceDraft,
  activeCount: number,
): SourceError | undefined {
  if (activeCount >= 32)
    return { field: 'source_url', message: 'Remove a source URL before adding another.' };
  const bytes = (value: string) => new TextEncoder().encode(value).length;
  if (bytes(label) > 80)
    return { field: 'label', message: 'Keep the placement label within 80 bytes.' };
  try {
    const url = new URL(source);
    // The server checks both the original URL and its normalized form without the fragment.
    url.hash = '';
    if (
      url.protocol !== 'https:' ||
      url.username !== '' ||
      url.password !== '' ||
      bytes(source) > 512 ||
      bytes(url.href) > 512
    )
      return {
        field: 'source_url',
        message: 'Enter an HTTPS source URL within 512 bytes and without credentials.',
      };
  } catch {
    return { field: 'source_url', message: 'Enter a public HTTPS source URL.' };
  }
  return undefined;
}

export async function appendSource(
  client: TriggerPublisherClient,
  document: TriggerDocument,
  source: SourceDraft,
  options: CommandOptions,
): Promise<TriggerDocument> {
  const placement = await client.triggers.createPlacement(document.id, source, {
    ...options,
    idempotencyKey: `${options.idempotencyKey}:placement`,
  });
  return { ...document, placements: [...document.placements, placement] };
}
