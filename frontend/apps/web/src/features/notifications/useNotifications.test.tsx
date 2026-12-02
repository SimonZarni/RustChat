import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { useNotifications } from './useNotifications'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); localStorage.clear() })

it('does not restore a previous account’s notifications after reset', async () => {
  let resolveInbox: ((response: Response) => void) | undefined
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    if (String(input) === '/api/v1/notifications?limit=50') return new Promise<Response>((resolve) => { resolveInbox = resolve })
    return new Response('{}', { status: 200 })
  })
  vi.stubGlobal('fetch', fetchMock)
  const onError = vi.fn()
  const onBrowserClick = vi.fn()
  const { result } = renderHook(() => useNotifications({ id: 'first', username: 'first', created_at: '2026-01-01T00:00:00Z' }, onError, onBrowserClick))
  await waitFor(() => expect(resolveInbox).toBeDefined())
  act(() => result.current.reset())
  await act(async () => { resolveInbox?.(new Response(JSON.stringify({ notifications: [{ id: 'private' }], unread_count: 1 }), { status: 200 })); await Promise.resolve() })
  expect(result.current.items).toEqual([])
  expect(result.current.unreadCount).toBe(0)
  expect(result.current.loadedForUser).toBeNull()
})

it('keeps the inbox current when the browser refuses to display an alert', async () => {
  class FailingNotification { static permission = 'granted'; constructor() { throw new Error('blocked') } }
  vi.stubGlobal('Notification', FailingNotification)
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
  localStorage.setItem('rustchat.browserNotifications', 'true')
  let received = false
  const item = { id: 'notice', kind: 'missed_call', created_at: '2026-01-01T00:00:00Z', read_at: null }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => new Response(JSON.stringify(String(input).includes('dnd-schedule') ? { enabled: false } : { notifications: received ? [item] : [], unread_count: received ? 1 : 0 }), { status: 200 })))
  const onError = vi.fn()
  const onClick = vi.fn()
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const { result } = renderHook(() => useNotifications(user, onError, onClick))
  await waitFor(() => expect(result.current.loadedForUser).toBe('me'))
  received = true
  await act(async () => { await result.current.refresh() })
  expect(result.current.unreadCount).toBe(1)
  expect(result.current.items[0]?.id).toBe('notice')
  expect(onError).not.toHaveBeenCalled()
})

it('suppresses in-tab alerts while quiet-hours settings cannot be loaded', async () => {
  const created = vi.fn()
  class FakeNotification { static permission = 'granted'; constructor() { created() } }
  vi.stubGlobal('Notification', FakeNotification)
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
  localStorage.setItem('rustchat.browserNotifications', 'true')
  let received = false
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (String(input).includes('dnd-schedule')) throw new Error('offline')
    return new Response(JSON.stringify({ notifications: received ? [{ id: 'notice', read_at: null }] : [], unread_count: received ? 1 : 0 }), { status: 200 })
  }))
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const onError = vi.fn()
  const onClick = vi.fn()
  const { result } = renderHook(() => useNotifications(user, onError, onClick))
  await waitFor(() => expect(result.current.loadedForUser).toBe('me'))
  received = true
  await act(async () => { await result.current.refresh() })
  expect(result.current.unreadCount).toBe(1)
  expect(created).not.toHaveBeenCalled()
})
