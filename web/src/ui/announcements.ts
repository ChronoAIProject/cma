import { clearAnnouncer } from '@react-aria/live-announcer';

/** What a screen reader was told stays readable for some seconds, unless this takes it away. */
export const forgetAnnouncements = () => clearAnnouncer('polite');
