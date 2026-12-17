export function handleDocumentSaveShortcut(
  event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'preventDefault'>,
  save: () => void,
) {
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 's') return false;
  event.preventDefault();
  save();
  return true;
}
