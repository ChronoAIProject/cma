import type { SettingsFailure } from './settingsFailure';
import type { OpaqueSettingsIntent, SettingsIntent, SettingsIntentJournal } from './settingsIntent';
import type { SettingsEditorAdapter } from './useSettingsEditor';

export interface WriteIntent<Proposal, Body> extends SettingsIntent<Body> {
  readonly proposal: Proposal;
  readonly phase: 'sending' | 'uncertain' | 'pending';
}
type ReentryIntent<Body> = OpaqueSettingsIntent<Body> & { readonly phase: 'reenter' };
export type Intent<Proposal, Body> = WriteIntent<Proposal, Body> | ReentryIntent<Body>;
export interface EditorState<View, Proposal, Body> {
  readonly snapshot?: View;
  readonly proposal?: Proposal;
  readonly editRevision: number;
  readonly editsDuringRead?: ReadonlySet<keyof Proposal>;
  readonly intent?: Intent<Proposal, Body>;
  readonly failure?: SettingsFailure;
  readonly refreshRequired: boolean;
  readonly reading: boolean;
  readonly saving: boolean;
  readonly confirmed: boolean;
  readonly retryAt: number;
  readonly storageBlocked?: boolean;
}

export function completeStoredIntent<Body>(
  journal: SettingsIntentJournal<Body> | undefined,
  key: string,
) {
  try {
    journal?.complete(key);
    return true;
  } catch {
    return false;
  }
}

export function hideDeniedContent<View, Proposal, Body>(
  state: EditorState<View, Proposal, Body>,
  journal: SettingsIntentJournal<Body> | undefined,
): EditorState<View, Proposal, Body> {
  const hidden = {
    ...state,
    snapshot: undefined,
    proposal: undefined,
    editsDuringRead: undefined,
    intent: undefined,
    failure: state.failure && {
      ...state.failure,
      message: 'You can’t change these preferences right now. Refresh the page to check whether you have access.',
    },
  };
  try {
    const retained = journal?.read();
    if (retained && 'recover' in retained)
      return { ...hidden, intent: { ...retained, phase: 'reenter' } };
    return hidden;
  } catch {
    return { ...hidden, storageBlocked: true };
  }
}

export function refreshedProposal<View, Proposal, Body>(
  adapter: SettingsEditorAdapter<View, Proposal, Body>,
  state: EditorState<View, Proposal, Body>,
  fresh: Proposal,
  editRevision: number,
): Proposal | undefined {
  const { snapshot, proposal } = state;
  if (snapshot !== undefined && proposal !== undefined) {
    const baseline = adapter.proposal(snapshot);
    if (adapter.mergeFields && proposal != null && baseline != null && fresh != null) {
      const merged = { ...fresh };
      for (const field of adapter.mergeFields) {
        if (proposal[field] !== baseline[field] || state.editsDuringRead?.has(field))
          merged[field] = proposal[field];
      }
      return merged;
    }
    if (!adapter.equal(proposal, baseline)) return proposal;
  }
  return state.editRevision !== editRevision ? proposal : fresh;
}
