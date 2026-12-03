import { botSetupHandoffKey } from '../state/persisted';
import {
  clearVerifiedHandoff,
  handoffGeneration,
  readVerifiedHandoff,
  stageVerifiedHandoff,
} from '../state/verifiedHandoff';

/** An untrusted suggestion, never an identity, permission grant, or creation command. */
export interface FatherDraft {
  readonly v: 1;
  readonly name: string;
  readonly instructions: string;
}

const bytes = (value: string) => new TextEncoder().encode(value).length;

export function validateFatherDraft(value: unknown): FatherDraft {
  if (value === null || typeof value !== 'object' || Array.isArray(value))
    throw new Error('The Bot Father setup link is invalid. Ask for a new setup link.');
  const draft = value as Record<string, unknown>;
  if (
    Object.keys(draft).sort().join(',') !== 'instructions,name,v' ||
    draft.v !== 1 ||
    typeof draft.name !== 'string' ||
    draft.name.trim() === '' ||
    bytes(draft.name) > 80 ||
    /\p{Cc}/u.test(draft.name) ||
    typeof draft.instructions !== 'string' ||
    draft.instructions.trim() === '' ||
    bytes(draft.instructions) > 4096 ||
    Array.from(draft.instructions).some(
      (character) => /\p{Cc}/u.test(character) && !'\t\n\r'.includes(character),
    )
  )
    throw new Error('Use a name of at most 80 bytes and instructions of at most 4 KB.');
  return { v: 1, name: draft.name, instructions: draft.instructions };
}

export function parseFatherDraft(search: string): FatherDraft | undefined {
  if (!new URLSearchParams(search).has('setup')) return undefined;
  if (search.length > 25000) throw new Error('The Bot Father setup link is too long.');
  const values = new URLSearchParams(search).getAll('setup');
  if (values.length !== 1 || (values[0]?.length ?? 0) > 5000)
    throw new Error('The Bot Father setup link is invalid.');
  try {
    return validateFatherDraft(JSON.parse(values[0] ?? ''));
  } catch {
    throw new Error('The Bot Father setup link is invalid. Ask for a new setup link.');
  }
}

let discardedLink: string | undefined;

/** Capture the suggestion before OAuth leaves for a clean return path. */
export function retainFatherDraftForSignIn(generation: number): void {
  if (generation !== handoffGeneration()) return;
  if (window.location.pathname !== '/bots/new') return;
  const draft = readSetupLink();
  if (draft !== undefined)
    stageVerifiedHandoff(botSetupHandoffKey, JSON.stringify(draft), generation);
}

export function readFatherDraft(owner: string): FatherDraft | undefined {
  const linked = readSetupLink();
  if (linked !== undefined) return linked;
  const saved = readVerifiedHandoff(botSetupHandoffKey, owner);
  return saved === undefined ? undefined : validateFatherDraft(JSON.parse(saved));
}

function readSetupLink() {
  if (discardedLink !== undefined && window.location.href === discardedLink) return undefined;
  discardedLink = undefined;
  return parseFatherDraft(window.location.search);
}

export function clearFatherDraftLink(): void {
  if (window.location.pathname === '/bots/new') {
    const url = new URL(window.location.href);
    if (!url.searchParams.has('setup')) return;
    url.searchParams.delete('setup');
    try {
      window.history.replaceState(
        window.history.state,
        '',
        `${url.pathname}${url.search}${url.hash}`,
      );
    } catch {
      discardedLink = window.location.href;
      console.warn('Could not remove the previous Bot setup link from browser history.');
    }
  }
}

export function clearFatherDraft(generation: number): void {
  if (generation !== handoffGeneration()) return;
  clearVerifiedHandoff(botSetupHandoffKey, generation);
  clearFatherDraftLink();
}
