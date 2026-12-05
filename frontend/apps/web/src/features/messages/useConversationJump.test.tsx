import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import type { ReactNode } from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogProvider } from '../../components/Dialogs'
import type { Message } from '../../types'
import { useConversation } from './useConversation'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const message = (id: string, sequence: number): Message => ({ id, conversation_id: 'c', sender_id: 'peer', sequence, client_message_id: `client-${id}`, content: id, created_at: '2026-11-30T00:00:00Z' })
const old = message('old', 2)
const recent = message('recent', 2000)
const newer = message('newer', 2001)
const wrapper = ({ children }: { children: ReactNode }) => <DialogProvider>{children}</DialogProvider>
const response = (value: unknown) => new Response(JSON.stringify(value))

it('loads a distant pin in one page, keeps newer live messages out of that window, and returns to the latest', async () => {
  let latest = [recent]
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/messages?before_sequence=3')) return response({ messages: [old], next_before: null })
    if (path.includes('/messages?limit=')) return response({ messages: latest, next_before: 1900 })
    if (path.endsWith('/members')) return response({ members: [] })
    if (path.includes('/reactions?')) return response({ reactions: [] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return response({ cursors: [] })
    return response({ cursor: { user_id: 'me', sequence: 2000 } })
  })
  vi.stubGlobal('fetch', fetchMock)
  const socket = { current: null }
  const onError = vi.fn(), onRead = vi.fn()
  const { result } = renderHook(() => useConversation('c', socket, onError, onRead), { wrapper })
  await waitFor(() => expect(result.current.activeMessages.map((item) => item.id)).toEqual(['recent']))
  await act(async () => { expect(await result.current.jumpToMessage(old)).toBe(true) })
  expect(result.current.viewingHistory).toBe(true)
  expect(result.current.activeMessages.map((item) => item.id)).toEqual(['old'])
  act(() => result.current.mergeMessages([newer]))
  expect(result.current.activeMessages.map((item) => item.id)).toEqual(['old'])
  latest = [newer, recent]
  await act(async () => { expect(await result.current.jumpToLatest()).toBe(true) })
  expect(result.current.viewingHistory).toBe(false)
  expect(result.current.activeMessages.map((item) => item.id)).toEqual(['recent', 'newer'])
  expect(fetchMock.mock.calls.filter(([path]) => String(path).includes('before_sequence=3'))).toHaveLength(1)
})

it('keeps the current history and reports an unavailable pinned message', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/messages?before_sequence=')) return response({ messages: [], next_before: null })
    if (path.includes('/messages?limit=')) return response({ messages: [recent], next_before: null })
    if (path.endsWith('/members')) return response({ members: [] })
    if (path.includes('/reactions?')) return response({ reactions: [] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return response({ cursors: [] })
    return response({ cursor: { user_id: 'me', sequence: 2000 } })
  }))
  const onError = vi.fn(), onRead = vi.fn()
  const socket = { current: null }
  const { result } = renderHook(() => useConversation('c', socket, onError, onRead), { wrapper })
  await waitFor(() => expect(result.current.activeMessages).toHaveLength(1))
  await act(async () => { expect(await result.current.jumpToMessage(old)).toBe(false) })
  expect(result.current.activeMessages[0]?.id).toBe('recent')
  expect(result.current.viewingHistory).toBe(false)
  expect(onError).toHaveBeenCalledWith(expect.stringContaining('no longer available'))
})

it('ignores a historical response after the user switches conversations', async () => {
  let finish!: (response: Response) => void
  const deferred = new Promise<Response>((resolve) => { finish = resolve })
  const other = { ...recent, id: 'other', conversation_id: 'd' }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/messages?before_sequence=')) return deferred
    if (path.includes('/messages?limit=')) return response({ messages: [path.includes('/d/') ? other : recent], next_before: null })
    if (path.endsWith('/members')) return response({ members: [] })
    if (path.includes('/reactions?')) return response({ reactions: [] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return response({ cursors: [] })
    return response({ cursor: { user_id: 'me', sequence: 2000 } })
  }))
  const onError = vi.fn(), onRead = vi.fn(), socket = { current: null }
  const { result, rerender } = renderHook(({ id }) => useConversation(id, socket, onError, onRead), { wrapper, initialProps: { id: 'c' } })
  await waitFor(() => expect(result.current.activeMessages[0]?.id).toBe('recent'))
  let pending!: Promise<boolean>
  act(() => { pending = result.current.jumpToMessage(old) })
  rerender({ id: 'd' })
  await waitFor(() => expect(result.current.activeMessages[0]?.id).toBe('other'))
  await act(async () => { finish(response({ messages: [old], next_before: null })); expect(await pending).toBe(false) })
  expect(result.current.activeMessages[0]?.id).toBe('other')
  expect(result.current.viewingHistory).toBe(false)
})

it('does not insert a completed send into a newly opened conversation', async () => {
  let finish!: (response: Response) => void
  const deferred = new Promise<Response>((resolve) => { finish = resolve })
  const other = { ...recent, id: 'other', conversation_id: 'd' }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.endsWith('/messages') && init?.method === 'POST') return deferred
    if (path.includes('/messages?limit=')) return response({ messages: [path.includes('/d/') ? other : recent], next_before: null })
    if (path.endsWith('/members')) return response({ members: [] })
    if (path.includes('/reactions?')) return response({ reactions: [] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return response({ cursors: [] })
    return response({ cursor: { user_id: 'me', sequence: 2000 } })
  }))
  const onError = vi.fn(), onRead = vi.fn(), socket = { current: null }
  const { result, rerender } = renderHook(({ id }) => useConversation(id, socket, onError, onRead), { wrapper, initialProps: { id: 'c' } })
  await waitFor(() => expect(result.current.activeMessages[0]?.id).toBe('recent'))
  let pending!: Promise<void>
  act(() => { pending = result.current.send('sent') })
  rerender({ id: 'd' })
  await waitFor(() => expect(result.current.activeMessages[0]?.id).toBe('other'))
  await act(async () => { finish(response({ message: message('sent', 2001) })); await pending })
  expect(result.current.activeMessages.map((item) => item.id)).toEqual(['other'])
})
