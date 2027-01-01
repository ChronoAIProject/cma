export function notificationsEnabled(): boolean {
  return import.meta.env.VITE_NOTIFICATIONS_ENABLED === 'true';
}
