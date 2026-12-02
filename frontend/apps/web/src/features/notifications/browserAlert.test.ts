import { afterEach, expect, it, vi } from 'vitest'
import { showBrowserAlert } from './browserAlert'
import type { Notification as InboxNotification } from './useNotifications'

afterEach(() => { vi.unstubAllGlobals(); localStorage.clear() })

it('deduplicates the same notification across tabs while preserving per-user isolation', async () => {
  const created = vi.fn()
  class FakeNotification { onclick: (() => void) | null = null; constructor() { created() } close() {} }
  vi.stubGlobal('Notification', FakeNotification)
  const request = vi.fn(async (_name: string, callback: () => void) => callback())
  vi.stubGlobal('navigator', { locks: { request } })
  const item = { id: 'notice-1' } as InboxNotification
  await Promise.all([showBrowserAlert('user-1', item, () => {}), showBrowserAlert('user-1', item, () => {})])
  expect(created).toHaveBeenCalledTimes(1)
  await showBrowserAlert('user-2', item, () => {})
  expect(created).toHaveBeenCalledTimes(2)
})

it('does not throw when the browser rejects alert creation', async () => {
  class FailingNotification { constructor() { throw new Error('permission revoked') } }
  vi.stubGlobal('Notification', FailingNotification)
  await expect(showBrowserAlert('user-1', { id: 'notice-2' } as InboxNotification, () => {})).resolves.toBeUndefined()
  expect(localStorage.getItem('rustchat.lastBrowserAlert:user-1')).toBeNull()
})
