export type DocumentScope = 'all' | 'owned' | 'shared';

export function emptyState(scope: DocumentScope, normalizedQuery: string) {
  if (normalizedQuery) {
    return {
      title: 'No matching documents',
      description: 'Try a different title or search term.',
    };
  }
  if (scope === 'shared') {
    return {
      title: 'No documents have been shared with you yet',
      description: 'When another owner shares a document with your account, it appears here.',
    };
  }
  return {
    title: 'A place for your next idea',
    description: 'Create a document, or save something your Agent makes.',
  };
}

export function searchStatusMessage(count: number, hasMore: boolean): string {
  if (count === 0) return '0 documents found';
  const noun = count === 1 ? 'document' : 'documents';
  return hasMore
    ? `${String(count)} ${noun} shown, more available`
    : `${String(count)} ${noun} found`;
}
