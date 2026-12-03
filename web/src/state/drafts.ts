import { decodeDraftSnapshot, fitsDraftSnapshot, type DraftSnapshot } from './drafts/codec';
import { readLegacyDrafts } from './legacyDrafts';
import { firstOpen, persisted } from './persisted';

interface Drafts extends DraftSnapshot {
  /** Returns whether the draft was accepted by this live store. */
  readonly save: (scope: string, text: string) => boolean;
  readonly clear: (scope: string) => void;
}

export function formDraftKey(scope: string) {
  if (!scope.trim()) throw new Error('Form draft scope is required.');
  return `form:${scope}`;
}

export function createDraftsStore(owner: string) {
  return persisted<Drafts, DraftSnapshot>(
    (set, get) => ({
      byScope: {},
      save: (scope, text) => {
        const byScope = { ...get().byScope, [scope]: text };
        if (!fitsDraftSnapshot(byScope)) {
          console.warn('Could not save a form draft with an invalid scope or payload.');
          return false;
        }
        set({ byScope });
        return get().byScope === byScope;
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
      decode: decodeDraftSnapshot,
      migrate: (_stored, version, storage) => {
        if (version !== firstOpen) throw new Error('Unsupported saved drafts version.');
        return { byScope: readLegacyDrafts(owner, storage) };
      },
    },
  );
}
