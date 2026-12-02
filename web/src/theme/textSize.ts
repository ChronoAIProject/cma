import { textSizePreference, type SystemTextSize } from '../state/textSize';
export type { SystemTextSize } from '../state/textSize';

export const SYSTEM_TEXT_SIZES: readonly SystemTextSize[] = ['small', 'medium', 'large'];
const SCALE: Record<SystemTextSize, string> = { small: '0.9', medium: '1', large: '1.15' };

export const storedTextSize = textSizePreference.read;

function apply(size: SystemTextSize) {
  document.documentElement.dataset.systemTextSize = size;
  document.documentElement.style.setProperty('--cma-system-font-scale', SCALE[size]);
}

export function setTextSize(size: SystemTextSize) {
  textSizePreference.set(size);
  apply(size);
}

export const useSystemTextSize = textSizePreference.useValue;

export function startTextSize() {
  return textSizePreference.start(apply);
}

export function textSizeLabel(size: SystemTextSize): string {
  return size.charAt(0).toUpperCase() + size.slice(1);
}
