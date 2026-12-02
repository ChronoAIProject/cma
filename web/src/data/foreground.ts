/** Revalidate on a foreground return while leaving hidden tabs idle. */
export function subscribeForeground(refresh: () => void) {
  const foreground = () => {
    if (document.visibilityState !== 'hidden') refresh();
  };
  document.addEventListener('visibilitychange', foreground);
  window.addEventListener('focus', foreground);
  return () => {
    document.removeEventListener('visibilitychange', foreground);
    window.removeEventListener('focus', foreground);
  };
}
