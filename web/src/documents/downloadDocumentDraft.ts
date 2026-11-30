export function downloadDocumentDraft(title: string, markdown: string) {
  const url = URL.createObjectURL(new Blob([markdown], { type: 'text/markdown;charset=utf-8' }));
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = `${
    Array.from(title, (character) =>
      character.charCodeAt(0) < 32 || '/\\'.includes(character) ? '-' : character,
    )
      .join('')
      .slice(0, 100) || 'document'
  }.md`;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
