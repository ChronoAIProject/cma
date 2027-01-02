/*
 * First-party notification glyph in the deepseek-harness-compatible icon set.
 * The surrounding vendored set's MIT notice is in
 * ../../styles/vendor/LICENSE-deepseek-harness.txt.
 */
import type { IconProps } from './props';

export const IconBellOutline16 = ({ size = 16, className }: IconProps) => (
  <svg
    width={size}
    height={size}
    className={className}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    xmlns="http://www.w3.org/2000/svg"
  >
    <path d="M6.5 13a1.6 1.6 0 0 0 3 0M13 10.5H3c1-1 1.3-2.3 1.3-4a3.7 3.7 0 0 1 7.4 0c0 1.7.3 3 1.3 4Z" />
  </svg>
);
