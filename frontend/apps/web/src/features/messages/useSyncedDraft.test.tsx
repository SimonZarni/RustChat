import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useSyncedDraft } from './useSyncedDraft'
import { StrictMode, type ReactNode } from 'react'

beforeEach(() => { localStorage.clear(); sessionStorage.clear() })
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

function server(initial = '') {
  let content = initial, revision = initial ? 1 : 0
  let lastOperation = '', lastContent = ''
  let offline = false, loseReply = false
  const fetchMock = vi.fn(async (_path: RequestInfo | URL, init?: RequestInit) => {
    if (offline) throw new Error('offline')
    if (init?.method === 'PUT') {
      const body = JSON.parse(String(init.body)) as { content: string; revision: number; operation_id: string }
      if (body.operation_id === lastOperation && body.content === lastContent) return new Response(JSON.stringify({ content, revision }))
      if (body.revision !== revision) return new Response(JSON.stringify({ error: { code: 'DRAFT_CONFLICT', message: 'conflict' } }), { status: 409 })
      content = body.content; revision++; lastOperation = body.operation_id; lastContent = body.content
      if (loseReply) { loseReply = false; throw new Error('lost response') }
    }
    return new Response(JSON.stringify({ content, revision }))
  })
  vi.stubGlobal('fetch', fetchMock)
  return { fetchMock, value: () => ({ content, revision }), remote: (value: string) => { content = value; revision++ }, offline: (value: boolean) => { offline = value }, loseReply: () => { loseReply = true } }
}

it('restores a server draft and saves edits', async () => {
  const remote = server('server text')
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(result.current.draft).toBe('server text'))
  act(() => result.current.update('edited'))
  await waitFor(() => expect(remote.value().content).toBe('edited'), { timeout: 5000 })
})

it('loads the server draft under Strict Mode effect replay', async () => {
  server('from server')
  const wrapper = ({ children }: { children: ReactNode }) => <StrictMode>{children}</StrictMode>
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'), { wrapper })
  await waitFor(() => expect(result.current.draft).toBe('from server'))
})

it('keeps both versions on a conflict and requires a choice', async () => {
  const remote = server('original')
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(result.current.draft).toBe('original'))
  remote.remote('other device')
  act(() => result.current.update('my edit'))
  await waitFor(() => expect(result.current.conflict?.content).toBe('other device'), { timeout: 5000 })
  expect(result.current.draft).toBe('my edit')
  act(() => result.current.resolve(true))
  await waitFor(() => expect(remote.value().content).toBe('my edit'), { timeout: 5000 })
})

it('preserves simultaneous edits from two tabs', async () => {
  const remote = server('shared')
  const first = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(first.result.current.draft).toBe('shared'))
  sessionStorage.clear()
  const second = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(second.result.current.draft).toBe('shared'))
  act(() => first.result.current.update('first tab'))
  await waitFor(() => expect(remote.value().content).toBe('first tab'), { timeout: 5000 })
  act(() => second.result.current.update('second tab'))
  await waitFor(() => expect(second.result.current.conflict?.content).toBe('first tab'), { timeout: 5000 })
  expect(second.result.current.draft).toBe('second tab')
})

it('keeps an offline draft and retries a lost response without creating another revision', async () => {
  const remote = server()
  const { result, unmount } = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(remote.fetchMock).toHaveBeenCalled())
  remote.loseReply()
  act(() => result.current.update('offline-safe'))
  await waitFor(() => expect(remote.value().revision).toBe(1), { timeout: 5000 })
  unmount()
  const restored = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(restored.result.current.draft).toBe('offline-safe'))
  await waitFor(() => expect(restored.result.current.status).toBe(''), { timeout: 5000 })
  expect(remote.value().revision).toBe(1)
})

it('keeps the message retry ID across a reload of the composer', () => {
  const remote = server(); remote.offline(true)
  const first = renderHook(() => useSyncedDraft('user', 'conversation'))
  let id = ''
  act(() => { first.result.current.update('retry'); id = first.result.current.sendId('same message') })
  first.unmount()
  const second = renderHook(() => useSyncedDraft('user', 'conversation'))
  expect(second.result.current.sendId('same message')).toBe(id)
  expect(second.result.current.sendId('different message')).not.toBe(id)
})

it('stores thread text separately from conversation text while offline', async () => {
  const remote = server(); remote.offline(true)
  const main = renderHook(() => useSyncedDraft('user', 'conversation'))
  const thread = renderHook(() => useSyncedDraft('user', 'conversation', 'root'))
  act(() => { main.result.current.update('main'); thread.result.current.update('thread') })
  expect(localStorage.getItem('rustchat:draft:user:conversation')).toBe('main')
  expect(localStorage.getItem('rustchat:draft:user:conversation:thread:root')).toBe('thread')
})

it('syncs a draft after connectivity returns', async () => {
  const remote = server(); remote.offline(true)
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'))
  act(() => result.current.update('offline edit'))
  await waitFor(() => expect(result.current.status).toContain('locally'))
  remote.offline(false)
  act(() => window.dispatchEvent(new Event('online')))
  await waitFor(() => expect(remote.value().content).toBe('offline edit'), { timeout: 5000 })
})

it('warns when neither local storage nor the server can save a draft', async () => {
  const remote = server(); remote.offline(true)
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('storage unavailable') })
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'))
  act(() => result.current.update('not safely stored'))
  await waitFor(() => expect(result.current.status).toContain('could not be saved'))
  expect(result.current.draft).toBe('not safely stored')
})

it('does not discard edits made while an earlier save is in flight', async () => {
  let content = '', revision = 0, release!: () => void
  const gate = new Promise<void>((resolve) => { release = resolve })
  let firstWrite = true
  vi.stubGlobal('fetch', vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'PUT') {
      const body = JSON.parse(String(init.body)) as { content: string; revision: number }
      if (firstWrite) { firstWrite = false; await gate }
      if (body.revision !== revision) return new Response('{}', { status: 409 })
      content = body.content; revision++
    }
    return new Response(JSON.stringify({ content, revision }))
  }))
  const { result } = renderHook(() => useSyncedDraft('user', 'conversation'))
  await waitFor(() => expect(result.current.current.current.revision).toBe(0))
  act(() => result.current.update('first'))
  await waitFor(() => expect(firstWrite).toBe(false), { timeout: 5000 })
  act(() => result.current.update('newer'))
  await act(async () => release())
  await waitFor(() => expect(content).toBe('newer'), { timeout: 10000 })
  expect(result.current.draft).toBe('newer')
})
