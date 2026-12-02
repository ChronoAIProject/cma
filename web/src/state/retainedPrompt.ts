import { readRetainedPromptIntent } from '../agent/transport/journal';

export function hasRetainedPromptIntent(viewer: string, agent: string): boolean {
  try {
    return readRetainedPromptIntent(window.sessionStorage, viewer, agent) !== undefined;
  } catch {
    // A blocked or unreadable journal cannot confirm an intent for this viewer.
    return false;
  }
}
