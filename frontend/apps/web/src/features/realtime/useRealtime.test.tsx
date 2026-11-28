import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { useRealtime } from './useRealtime'
import type { CommunityState } from '../communities/useCommunities'
import type { ConversationState } from '../messages/useConversation'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('subscribes to direct conversations for presence and clears typing when changing chats', async () => {
  class Socket {
    static OPEN = 1
    static latest: Socket
    readyState = 1
    sent: string[] = []
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: (() => void) | null = null
    constructor() { Socket.latest = this }
    send(value: string) { this.sent.push(value) }
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const conversation = { activeIdRef: { current: 'one' }, resync: vi.fn(async () => {}) } as unknown as ConversationState
  const communities = { selectedCommunityIdRef: { current: null }, loadCommunities: vi.fn(async () => {}) } as unknown as CommunityState
  const socketRef = { current: null }
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const ids = ['one', 'two']
  const { result, rerender } = renderHook(({ activeId }) => useRealtime({ user, activeId, socketRef, conversation, communities, onNotification: () => {}, presenceConversationIds: ids }), { initialProps: { activeId: 'one' } })
  await act(async () => { await Socket.latest.onopen?.() })
  await waitFor(() => expect(Socket.latest.sent.some((s) => s.includes('"conversation_id":"two"'))).toBe(true))
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'presence.updated', payload: { user_id: 'peer', online: true } }) })))
  expect(result.current.presence.peer).toBe(true)
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'typing.started', conversation_id: 'one', payload: { user_id: 'first' } }) })))
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'typing.started', conversation_id: 'one', payload: { user_id: 'second' } }) })))
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'typing.stopped', conversation_id: 'one', payload: { user_id: 'first' } }) })))
  expect(result.current.typingUserId).toBe('second')
  conversation.activeIdRef.current = 'two'
  rerender({ activeId: 'two' })
  expect(result.current.typingUserId).toBeNull()
  act(() => Socket.latest.onclose?.())
  expect(result.current.presence).toEqual({})
})
