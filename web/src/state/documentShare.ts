import { router } from '../routing/router';
import { readSearch } from '../routing/routes';
import { documentShareHandoffPrefix } from './persisted';
import {
  handoffGeneration,
  isVerifiedHandoffOwner,
  readVerifiedHandoff,
  stageVerifiedHandoff,
  validShareToken as validDocumentShareToken,
} from './verifiedHandoff';

export { validDocumentShareToken };

function fragmentToken(id: string): string | undefined {
  const at = router.location();
  const { route } = at.visit;
  if (route.kind !== 'document' || route.documentId !== id) return undefined;
  const value = new URLSearchParams(readSearch('document', at).hash).get('token');
  return validDocumentShareToken(value) ? value : undefined;
}

function clearFragment() {
  if (!router.setSearch('document', { hash: '' }, router.location().pathname))
    throw new Error('The browser kept the share token in the address.');
}

/** Put fresh link authority in tab storage before leaving for sign-in. */
export function retainDocumentShareForSignIn(id: string, generation = handoffGeneration()) {
  if (generation !== handoffGeneration()) return;
  const token = fragmentToken(id);
  if (!token) return;
  try {
    stageVerifiedHandoff(documentShareHandoffPrefix + id, token, generation);
    clearFragment();
  } catch {
    throw new Error('Allow session storage, then reopen the document link to sign in.');
  }
}

export function claimDocumentShareToken(id: string, viewer: string): string | undefined {
  if (!isVerifiedHandoffOwner(viewer)) return undefined;
  const key = documentShareHandoffPrefix + id;
  const token = fragmentToken(id);
  if (token) {
    clearFragment();
    try {
      stageVerifiedHandoff(key, token, handoffGeneration());
    } catch {
      console.warn('Could not save the document share handoff for reload.');
    }
    return token;
  }
  try {
    return readVerifiedHandoff(key, viewer);
  } catch {
    console.warn('Could not verify a saved document share handoff.');
    return undefined;
  }
}
