import { persisted, firstOpen } from './persisted';
import { readLegacyDrafts } from './legacyDrafts';

interface DraftSnapshot {
  readonly byScope: Readonly<Record<string, string>>;
}

interface Drafts extends DraftSnapshot {
  readonly save: (scope: string, text: string) => void;
  readonly clear: (scope: string) => void;
}

function usableScope(scope: string) {
  return scope.length > 0 && !Object.hasOwn(Object.prototype, scope);
}

function decode(stored: unknown): DraftSnapshot {
  if (stored === null || typeof stored !== 'object' || !('byScope' in stored))
    throw new Error('Invalid saved drafts.');
  const { byScope } = stored;
  if (byScope === null || typeof byScope !== 'object' || Array.isArray(byScope))
    throw new Error('Invalid saved draft scopes.');
  const entries = Object.entries(byScope);
  if (!entries.every(([scope, draft]) => usableScope(scope) && typeof draft === 'string'))
    throw new Error('Invalid saved draft entry.');
  return { byScope: Object.fromEntries(entries) };
}

export function createDraftsStore(owner: string) {
  return persisted<Drafts, DraftSnapshot>(
    (set) => ({
      byScope: {},
      save: (scope, text) => {
        if (!usableScope(scope)) throw new Error('Draft scope is invalid.');
        set(({ byScope }) => ({ byScope: { ...byScope, [scope]: text } }));
      },
      clear: (scope) =>
        set(({ byScope }) => {
          const remaining = { ...byScope };
          delete remaining[scope];
          return { byScope: remaining };
        }),
    }),
    {
      name: 'drafts',
      owner,
      version: 1,
      partialize: ({ byScope }) => ({ byScope }),
      decode,
      migrate: (_stored, version, storage) => {
        if (version !== firstOpen) throw new Error('Unsupported saved drafts version.');
        return { byScope: readLegacyDrafts(owner, storage) };
      },
    },
  );
}
