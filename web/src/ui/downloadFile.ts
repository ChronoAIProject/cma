export function downloadFile({ blob, filename }: { blob: Blob; filename: string }) {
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
