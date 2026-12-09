import { useUnsavedFormNavigation } from '../ui/forms/useUnsavedFormNavigation';

export function useProfileDraftNavigation(dirty: boolean, description: string) {
  const { navigationPrompt, release } = useUnsavedFormNavigation(dirty, {
    title: 'Leave without saving?',
    description,
    leaveLabel: 'Leave without saving',
  });
  return { prompt: navigationPrompt, release };
}

export function ProfileDraftNavigation({
  dirty,
  description,
}: {
  readonly dirty: boolean;
  readonly description: string;
}) {
  return useProfileDraftNavigation(dirty, description).prompt;
}
