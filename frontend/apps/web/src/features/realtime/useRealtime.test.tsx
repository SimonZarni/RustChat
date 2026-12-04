import { act, cleanup, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { useRealtime } from './useRealtime'
import type { CommunityState } from '../communities/useCommunities'
import type { ConversationState } from '../messages/useConversation'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.useRealTimers() })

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

it('updates a thread root and tells an open thread, but keeps thread replies out of the channel', async () => {
  class Socket {
    static OPEN = 1
    static latest: Socket
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: (() => void) | null = null
    constructor() { Socket.latest = this }
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const conversation = { activeIdRef: { current: 'one' }, resync: vi.fn(async () => {}), refreshThreadRoot: vi.fn(async () => {}), mergeMessages: vi.fn(), refreshAttachments: vi.fn(), recordDelivered: vi.fn(), markRead: vi.fn() } as unknown as ConversationState
  const communities = { selectedCommunityIdRef: { current: null }, loadCommunities: vi.fn(async () => {}) } as unknown as CommunityState
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const socketRef = { current: null }
  const noIds: string[] = []
  const onNotification = () => {}
  renderHook(() => useRealtime({ user, activeId: 'one', socketRef, conversation, communities, onNotification, presenceConversationIds: noIds }))
  await act(async () => { await Socket.latest.onopen?.() })
  const heard: unknown[] = []
  const listener = (event: Event) => heard.push((event as CustomEvent).detail)
  window.addEventListener('rustchat:thread-updated', listener)
  const send = (data: object) => act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify(data) })))
  send({ type: 'thread.updated', conversation_id: 'one', payload: { thread_root_id: 'root' } })
  expect(conversation.refreshThreadRoot).toHaveBeenCalledWith('root')
  expect(heard).toEqual([{ root: 'root', conversation: 'one' }])
  // An update for a conversation that is not open is ignored.
  send({ type: 'thread.updated', conversation_id: 'two', payload: { thread_root_id: 'other' } })
  expect(conversation.refreshThreadRoot).toHaveBeenCalledTimes(1)
  // A reply arrives as an ordinary message event but never joins the channel timeline.
  send({ type: 'message.created', conversation_id: 'one', sequence: 5, payload: { message_id: 'r1', sender_id: 'peer', client_message_id: 'k', content: 'in thread', thread_root_id: 'root' } })
  expect(conversation.mergeMessages).not.toHaveBeenCalled()
  send({ type: 'message.created', conversation_id: 'one', sequence: 6, payload: { message_id: 'm2', sender_id: 'peer', client_message_id: 'k2', content: 'top level' } })
  expect(conversation.mergeMessages).toHaveBeenCalledTimes(1)
  send({ type: 'message.created', conversation_id: 'one', sequence: 7, payload: { message_id: 'r2', sender_id: 'peer', client_message_id: 'k3', content: 'shared', thread_root_id: 'root', also_in_channel: true } })
  expect(conversation.mergeMessages).toHaveBeenCalledWith([expect.objectContaining({ id: 'r2', thread_root_id: 'root', also_in_channel: true })])
  window.removeEventListener('rustchat:thread-updated', listener)
})

it('acknowledges delivery without marking new messages read while viewing older history', async () => {
  class Socket {
    static OPEN = 1
    static latest: Socket
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: (() => void) | null = null
    constructor() { Socket.latest = this }
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const conversation = { viewingHistory: true, activeIdRef: { current: 'one' }, resync: vi.fn(async () => {}), mergeMessages: vi.fn(), refreshAttachments: vi.fn(), recordDelivered: vi.fn(), markRead: vi.fn() } as unknown as ConversationState
  const communities = { selectedCommunityIdRef: { current: null }, loadCommunities: vi.fn(async () => {}) } as unknown as CommunityState
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const socketRef = { current: null }
  renderHook(() => useRealtime({ user, activeId: 'one', socketRef, conversation, communities, onNotification: () => {} }))
  await act(async () => { await Socket.latest.onopen?.() })
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'message.created', conversation_id: 'one', sequence: 2001, payload: { message_id: 'new', sender_id: 'peer', client_message_id: 'key', content: 'new' } }) })))
  expect(conversation.recordDelivered).toHaveBeenCalledWith(2001)
  expect(conversation.markRead).not.toHaveBeenCalled()
})

it('refreshes the conversation list on activity without creating notifications', async () => {
  class Socket {
    static OPEN = 1
    static latest: Socket
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: (() => void) | null = null
    constructor() { Socket.latest = this }
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const conversation = { activeIdRef: { current: null }, resync: vi.fn(async () => {}) } as unknown as ConversationState
  const communities = { selectedCommunityIdRef: { current: null }, loadCommunities: vi.fn(async () => {}) } as unknown as CommunityState
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const onNotification = vi.fn()
  const onConversationActivity = vi.fn()
  const socketRef = { current: null }
  renderHook(() => useRealtime({ user, activeId: null, socketRef, conversation, communities, onNotification, onConversationActivity }))
  await act(async () => { await Socket.latest.onopen?.() })
  expect(onConversationActivity).not.toHaveBeenCalled()
  act(() => Socket.latest.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'conversation.activity', payload: { kind: 'conversation_activity' } }) })))
  expect(onConversationActivity).toHaveBeenCalledTimes(1)
  expect(onNotification).not.toHaveBeenCalled()
})

it('refreshes notifications and voice invitations after reconnect', async () => {
  vi.useFakeTimers()
  class Socket {
    static OPEN = 1
    static instances: Socket[] = []
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: (() => void) | null = null
    constructor() { Socket.instances.push(this) }
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const conversation = { activeIdRef: { current: null }, resync: vi.fn(async () => {}) } as unknown as ConversationState
  const communities = { selectedCommunityIdRef: { current: null }, loadCommunities: vi.fn(async () => {}) } as unknown as CommunityState
  const user = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
  const onNotification = vi.fn()
  const onVoiceCall = vi.fn()
  const socketRef = { current: null }
  renderHook(() => useRealtime({ user, activeId: null, socketRef, conversation, communities, onNotification, onVoiceCall }))
  await act(async () => { await Socket.instances[0]!.onopen?.() })
  expect(onVoiceCall).toHaveBeenCalledTimes(1)
  act(() => Socket.instances[0]!.onclose?.())
  act(() => vi.advanceTimersByTime(800))
  await act(async () => { await Socket.instances[1]!.onopen?.() })
  expect(onVoiceCall).toHaveBeenCalledTimes(2)
  expect(onNotification).toHaveBeenCalledTimes(1)
})
