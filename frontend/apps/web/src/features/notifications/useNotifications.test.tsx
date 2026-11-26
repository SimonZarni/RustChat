import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { useNotifications } from './useNotifications'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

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
