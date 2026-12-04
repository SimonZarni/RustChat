import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { usePinnedMessages } from './usePinnedMessages'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('updates pins after writes and realtime hints and reloads after reconnect', async () => {
  let pinned = false
  const message = { id: 'm', conversation_id: 'c', content: 'hello' }
  const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'PUT') { pinned = true; return new Response(null, { status: 204 }) }
    if (init?.method === 'DELETE') { pinned = false; return new Response(null, { status: 204 }) }
    return new Response(JSON.stringify({ messages: pinned ? [message] : [] }))
  })
  vi.stubGlobal('fetch', fetchMock)
  const { result } = renderHook(() => usePinnedMessages('c'))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1))
  await act(async () => { await result.current.toggle(message as never) })
  expect(result.current.ids.has('m')).toBe(true)
  pinned = false
  act(() => window.dispatchEvent(new CustomEvent('rustchat:pins-updated', { detail: 'c' })))
  await waitFor(() => expect(result.current.ids.has('m')).toBe(false))
  const before = fetchMock.mock.calls.length
  act(() => window.dispatchEvent(new Event('rustchat:pins-reconnected')))
  await waitFor(() => expect(fetchMock.mock.calls.length).toBeGreaterThan(before))
})

it('shows a clear error when pinning is denied', async () => {
  vi.stubGlobal('fetch', vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => init?.method
    ? new Response(JSON.stringify({ error: { message: 'Not found' } }), { status: 404 })
    : new Response(JSON.stringify({ messages: [] }))))
  const { result } = renderHook(() => usePinnedMessages('c'))
  await act(async () => { await result.current.toggle({ id: 'm', conversation_id: 'c' } as never) })
  expect(result.current.error).toContain('may need permission')
})
