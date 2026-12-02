import type { Notification as InboxNotification } from './useNotifications'

/** Best-effort cross-tab deduplication; the inbox remains authoritative. */
export async function showBrowserAlert(userId: string, item: InboxNotification, onClick: (item: InboxNotification) => void, isCurrent: () => boolean = () => true): Promise<void> {
  const key = `rustchat.lastBrowserAlert:${userId}`
  const show = () => {
    if (!isCurrent()) return
    try { if (localStorage.getItem(key) === item.id) return } catch { /* Deduplication is unavailable. */ }
    try {
      const alert = new Notification('RustChat', { body: 'You have a new notification.', icon: '/favicon.svg', tag: 'rustchat-unread' })
      alert.onclick = () => { window.focus(); alert.close(); onClick(item) }
      try { localStorage.setItem(key, item.id) } catch { /* Storage can be disabled. */ }
    } catch { /* Browser alerts are optional; never interrupt inbox refresh. */ }
  }
  try {
    if (navigator.locks?.request) await navigator.locks.request(`rustchat-browser-alert:${userId}`, show)
    else show()
  } catch { show() }
}
