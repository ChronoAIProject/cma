import { firstOpen, persisted, tabStorage } from './persisted';

const draftStore = 'channel-draft';

export function channelDraftStorageKey(owner: string) {
  return `cma:${draftStore}:user:${encodeURIComponent(owner)}`;
}

export function readChannelRecord(key: string) {
  return tabStorage().getItem(key);
}

export function writeChannelRecord(key: string, value: unknown) {
  tabStorage().setItem(key, JSON.stringify(value));
}

export function clearChannelRecord(key: string) {
  tabStorage().removeItem(key);
}

interface DraftState<Draft> {
  readonly draft: Draft | null;
  readonly save: (draft: Draft | null) => void;
}

export function openChannelDraft<Draft>(
  owner: string,
  legacyKey: string,
  decode: (value: unknown) => Draft | undefined,
  decodeLegacy: (raw: string) => Draft | undefined,
) {
  return persisted<DraftState<Draft>, Pick<DraftState<Draft>, 'draft'>>(
    (set) => ({ draft: null, save: (draft) => set({ draft }) }),
    {
      name: draftStore,
      owner,
      version: 1,
      partialize: ({ draft }) => ({ draft }),
      decode: (saved) => {
        if (saved === null || typeof saved !== 'object' || !('draft' in saved))
          throw new Error('Invalid saved channel draft.');
        if (saved.draft === null) return { draft: null };
        const draft = decode(saved.draft);
        if (!draft) throw new Error('Invalid saved channel draft.');
        return { draft };
      },
      migrate: (_saved, version, storage) => {
        if (version !== firstOpen) throw new Error('Unsupported channel draft version.');
        const raw = storage.getItem(legacyKey);
        if (raw === null) return { draft: null };
        try {
          return { draft: decodeLegacy(raw) ?? null };
        } catch {
          console.warn('Could not restore an older channel draft. Its record was preserved.');
          return { draft: null };
        }
      },
    },
  );
}

export function partitionResetStorageKey(owner: string, record: string, channel: string) {
  return 'cma.eg.partition-reset:v1:' + JSON.stringify([owner, record, channel]);
}
