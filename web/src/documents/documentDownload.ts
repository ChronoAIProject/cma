export function downloadDocumentFile({ blob, filename }: { blob: Blob; filename: string }) {
  const anchor = document.createElement('a');
  const url = URL.createObjectURL(blob);
  try {
    anchor.href = url;
    anchor.download = filename;
    document.body.append(anchor);
    anchor.click();
  } finally {
    anchor.remove();
    // Let the browser consume the download before releasing its backing object.
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
}

export function downloadDocumentDraft(title: string, markdown: string) {
  const name = Array.from(title, (character) =>
    character.charCodeAt(0) < 32 || '/\\'.includes(character) ? '-' : character,
  )
    .join('')
    .slice(0, 100);
  downloadDocumentFile({
    blob: new Blob([markdown], { type: 'text/markdown;charset=utf-8' }),
    filename: `${name || 'document'}.md`,
  });
}
