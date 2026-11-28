import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { useVoiceHistory, type VoiceHistoryItem } from './useVoiceHistory'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const call = (id: string, minute: number, extra: Partial<VoiceHistoryItem> = {}): VoiceHistoryItem => ({
  id, caller_id: 'a', caller_username: 'alice', status: 'answered', created_at: `2026-11-28T10:${String(minute).padStart(2, '0')}:00Z`, ...extra,
})
const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })

it('loads older pages by cursor and keeps them when the newest page refreshes', async () => {
  let newest = [call('c3', 30), call('c2', 20)]
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('before=cursor-1')) return json({ calls: [call('c1', 10)], next_cursor: null })
    return json({ calls: newest, next_cursor: 'cursor-1' })
  })
  vi.stubGlobal('fetch', fetchMock)
  const { result } = renderHook(() => useVoiceHistory('me', 'conversation-1', true))
  await waitFor(() => expect(result.current.calls.map((item) => item.id)).toEqual(['c3', 'c2']))
  expect(result.current.hasMore).toBe(true)
  expect(String(fetchMock.mock.calls[0]?.[0])).toContain('/api/v1/conversations/conversation-1/voice-calls?limit=50')

  await act(async () => { await result.current.loadOlder() })
  expect(result.current.calls.map((item) => item.id)).toEqual(['c3', 'c2', 'c1'])
  expect(result.current.hasMore).toBe(false)

  // A newer call arrives and c2 gains a duration; the older page survives the refresh.
  newest = [call('c4', 40), call('c3', 30), call('c2', 20, { duration_secs: 252 })]
  await act(async () => { await result.current.refresh() })
  expect(result.current.calls.map((item) => item.id)).toEqual(['c4', 'c3', 'c2', 'c1'])
  expect(result.current.calls.find((item) => item.id === 'c2')?.duration_secs).toBe(252)
  expect(result.current.hasMore).toBe(false)
})

it('does not request older pages when there are none or the history is disabled', async () => {
  const fetchMock = vi.fn(async () => json({ calls: [call('c1', 10)], next_cursor: null }))
  vi.stubGlobal('fetch', fetchMock)
  const { result } = renderHook(() => useVoiceHistory('me', 'conversation-1', true))
  await waitFor(() => expect(result.current.calls).toHaveLength(1))
  await act(async () => { await result.current.loadOlder() })
  expect(fetchMock).toHaveBeenCalledTimes(1)
  const disabled = renderHook(() => useVoiceHistory('me', 'conversation-1', false))
  expect(disabled.result.current.calls).toEqual([])
  expect(disabled.result.current.hasMore).toBe(false)
})
