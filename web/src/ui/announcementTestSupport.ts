import { destroyAnnouncer } from '@react-aria/live-announcer';

/** Release the shared announcement queue between independent component tests. */
export function resetAnnouncements() {
  destroyAnnouncer();
}
