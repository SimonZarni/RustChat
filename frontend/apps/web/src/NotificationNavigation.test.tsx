import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import App from './App'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); localStorage.removeItem('rustchat.browserNotifications'); window.history.replaceState({}, '', '/') })

function setup(delayRefresh = false, initialReceived = false) {
  class FakeWebSocket {
    static OPEN = 1
    static latest: FakeWebSocket | null = null
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onerror: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    constructor() { FakeWebSocket.latest = this }
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const conversation = { id: 'new-conversation', kind: 'direct', created_by: 'user-1', created_at: '2026-11-15T00:00:00Z', members: ['user-1', 'user-2'] }
  const message = { id: 'message-1', conversation_id: conversation.id, sender_id: 'user-1', sequence: 1, client_message_id: 'client-1', content: 'Hello from chatone', created_at: '2026-11-15T00:00:00Z' }
  const notification = { id: 'notification-1', kind: 'direct_message', actor_id: 'user-1', actor_username: 'chatone', conversation_id: conversation.id, message_id: message.id, community_id: null, event_type: null, created_at: message.created_at, read_at: null }
  let received = initialReceived
  let releaseRefresh: (() => void) | undefined
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
    if (path === '/api/v1/auth/me') return json({ user: { id: 'user-2', username: 'chattwo', created_at: message.created_at } })
    if (path === '/api/v1/communities') return json({ communities: [] })
    if (path === '/api/v1/conversations?limit=100') {
      if (received && delayRefresh) return new Promise<Response>((resolve) => { releaseRefresh = () => resolve(json({ conversations: [] })) })
      return json({ conversations: received ? [conversation] : [] })
    }
    if (path === '/api/v1/notifications?limit=50') return json({ notifications: received ? [notification] : [], unread_count: received ? 1 : 0 })
    if (path === `/api/v1/conversations/${conversation.id}`) return json({ conversation })
    if (path.endsWith('/messages?limit=50')) return json({ messages: [message], next_before: null })
    if (path.endsWith('/members')) return json({ members: [{ id: 'user-1', username: 'chatone' }, { id: 'user-2', username: 'chattwo' }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return json({ cursors: [] })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/read') && init?.method === 'PUT') return new Response(null, { status: 204 })
    if (path.endsWith('/read-cursor') || path.endsWith('/delivery-cursor')) return json({ cursor: { user_id: 'user-2', sequence: 1 } })
    return json({})
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  return {
    fetchMock,
    // Waits until the app has opened its socket and issued its first conversation request. Sending the event earlier races
    // with that first load, which would then see the new conversation and open it as if nothing had happened yet.
    receive: async () => {
      await waitFor(() => {
        expect(FakeWebSocket.latest).not.toBeNull()
        expect(fetchMock.mock.calls.some(([input]) => String(input) === '/api/v1/conversations?limit=100')).toBe(true)
      })
      await act(async () => { await Promise.resolve() })
      received = true
      act(() => FakeWebSocket.latest?.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'notification.created' }) })))
    },
    release: () => releaseRefresh?.(),
  }
}

it('shows a newly received direct conversation without opening it automatically', async () => {
  const { receive } = setup()
  expect(await screen.findByText('No conversations yet')).toBeInTheDocument()
  await receive()
  await waitFor(() => expect(screen.queryByText('No conversations yet')).not.toBeInTheDocument())
  expect(await within(screen.getByLabelText('Conversations')).findByText('chatone')).toBeInTheDocument()
  expect(screen.getByRole('heading', { name: 'Your messages' })).toBeInTheDocument()
})

it('opens a new direct message even while the conversation-list refresh is delayed', async () => {
  const { receive, release } = setup(true)
  expect(await screen.findByText('No conversations yet')).toBeInTheDocument()
  await receive()
  fireEvent.click(await screen.findByRole('button', { name: /Notifications, 1 unread/ }))
  fireEvent.click(await screen.findByRole('button', { name: /@chatone sent you a message/ }))
  expect(await screen.findByText('Hello from chatone')).toBeInTheDocument()
  act(() => release())
  await waitFor(() => expect(screen.queryByText('No conversations yet')).not.toBeInTheDocument())
})

it('opens a mentioned channel in the correct community', async () => {
  class FakeWebSocket {
    static OPEN = 1
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onerror: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const notification = { id: 'n1', kind: 'mention', actor_id: 'user-1', actor_username: 'chatone', conversation_id: 'channel-conversation', message_id: 'm1', community_id: 'c2', event_type: null, created_at: '2026-11-15T00:00:00Z', read_at: null }
  const community = (id: string, name: string) => ({ id, name, owner_id: 'user-1', description: '', member_count: 2, created_at: notification.created_at })
  const channel = { id: 'ch2', community_id: 'c2', conversation_id: 'channel-conversation', category_id: null, channel_type: 'text', name: 'garden', description: '', position: 0, read_only: false, created_at: notification.created_at }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
    if (path === '/api/v1/auth/me') return json({ user: { id: 'user-2', username: 'chattwo', created_at: notification.created_at } })
    if (path === '/api/v1/communities') return json({ communities: [community('c1', 'First'), community('c2', 'Second')] })
    if (path === '/api/v1/conversations?limit=100') return json({ conversations: [] })
    if (path === '/api/v1/notifications?limit=50') return json({ notifications: [notification], unread_count: 1 })
    if (path.endsWith('/channels')) return json({ channels: path.includes('/c2/') ? [channel] : [] })
    if (path.endsWith('/categories')) return json({ categories: [] })
    if (path.endsWith('/messages?limit=50')) return json({ messages: [{ id: 'm1', conversation_id: 'channel-conversation', sender_id: 'user-1', sequence: 1, client_message_id: 'x', content: 'Hello from the garden', created_at: notification.created_at }], next_before: null })
    if (path.endsWith('/members')) return json({ members: [{ id: 'user-1', username: 'chatone' }, { id: 'user-2', username: 'chattwo' }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return json({ cursors: [] })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/read') && init?.method === 'PUT') return new Response(null, { status: 204 })
    if (path.endsWith('/read-cursor') || path.endsWith('/delivery-cursor')) return json({ cursor: { user_id: 'user-2', sequence: 1 } })
    return json({})
  }))
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: /Notifications, 1 unread/ }))
  fireEvent.click(await screen.findByRole('button', { name: /@chatone mentioned you/ }))
  expect(await screen.findByText('Hello from the garden')).toBeInTheDocument()
  expect(screen.getByRole('heading', { name: 'garden' })).toBeInTheDocument()
  expect(screen.getByRole('button', { name: /Second/ })).toHaveClass('selected')
})

it('opens a new direct message when its in-tab browser alert is clicked', async () => {
  class BrowserNotification {
    static permission = 'granted'
    static latest: BrowserNotification | null = null
    onclick: (() => void) | null = null
    constructor() { BrowserNotification.latest = this }
    close() {}
  }
  vi.stubGlobal('Notification', BrowserNotification)
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
  vi.spyOn(window, 'focus').mockImplementation(() => {})
  localStorage.setItem('rustchat.browserNotifications', 'true')
  const { receive } = setup()
  expect(await screen.findByText('No conversations yet')).toBeInTheDocument()
  await receive()
  await waitFor(() => expect(BrowserNotification.latest).not.toBeNull())
  act(() => BrowserNotification.latest?.onclick?.())
  expect(await screen.findByText('Hello from chatone')).toBeInTheDocument()
})

it('opens a message from a background push link after loading notifications', async () => {
  window.history.replaceState({}, '', '/?message_notification=message-1')
  setup(false, true)
  expect(await screen.findByText('Hello from chatone')).toBeInTheDocument()
  expect(window.location.search).toBe('')
})

it('opens the thread of a thread-reply notification', async () => {
  class FakeWebSocket {
    static OPEN = 1
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onerror: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const created = '2026-11-15T00:00:00Z'
  const notification = { id: 'n1', kind: 'thread_reply', actor_id: 'user-1', actor_username: 'chatone', conversation_id: 'channel-conversation', message_id: 'reply-1', thread_root_id: 'root-1', community_id: 'c1', event_type: null, created_at: created, read_at: null }
  const community = { id: 'c1', name: 'First', owner_id: 'user-1', description: '', member_count: 2, created_at: created }
  const channel = { id: 'ch1', community_id: 'c1', conversation_id: 'channel-conversation', category_id: null, channel_type: 'text', name: 'garden', description: '', position: 0, read_only: false, created_at: created }
  const root = { id: 'root-1', conversation_id: 'channel-conversation', sender_id: 'user-2', sequence: 1, client_message_id: 'x', content: 'Original question', created_at: created, reply_count: 1 }
  const threadReply = { id: 'reply-1', conversation_id: 'channel-conversation', sender_id: 'user-1', sequence: 2, client_message_id: 'y', thread_root_id: 'root-1', content: 'An answer in the thread', created_at: created }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
    if (path === '/api/v1/auth/me') return json({ user: { id: 'user-2', username: 'chattwo', created_at: created } })
    if (path === '/api/v1/communities') return json({ communities: [community] })
    if (path === '/api/v1/conversations?limit=100') return json({ conversations: [] })
    if (path === '/api/v1/notifications?limit=50') return json({ notifications: [notification], unread_count: 1 })
    if (path.endsWith('/channels')) return json({ channels: [channel] })
    if (path.endsWith('/categories')) return json({ categories: [] })
    if (path.endsWith('/messages?limit=50')) return json({ messages: [root], next_before: null, thread_unread: { 'root-1': 1 } })
    if (path.includes('/thread?')) return json({ root, replies: [threadReply], next_before: null, read_sequence: 0, unread_count: 1 })
    if (path.endsWith('/members')) return json({ members: [{ id: 'user-1', username: 'chatone' }, { id: 'user-2', username: 'chattwo' }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return json({ cursors: [] })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/read') && init?.method === 'PUT') return new Response(null, { status: 204 })
    if (path.endsWith('/read-cursor') || path.endsWith('/delivery-cursor')) return json({ cursor: { user_id: 'user-2', sequence: 1 } })
    return json({})
  }))
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: /Notifications, 1 unread/ }))
  fireEvent.click(await screen.findByRole('button', { name: /@chatone replied in a thread/ }))
  expect(await screen.findByText('An answer in the thread')).toBeInTheDocument()
  expect(screen.getByRole('heading', { name: 'Thread' })).toBeInTheDocument()
})

it('opens a channel thread from the followed threads inbox', async () => {
  class FakeWebSocket {
    static OPEN = 1
    readyState = 1
    onopen: (() => void) | null = null
    onclose: (() => void) | null = null
    onerror: (() => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    send() {}
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const created = '2026-11-15T00:00:00Z'
  const notification = { id: 'n1', kind: 'thread_reply', actor_id: 'user-1', actor_username: 'chatone', conversation_id: 'channel-conversation', message_id: 'reply-1', thread_root_id: 'root-1', community_id: 'c1', event_type: null, created_at: created, read_at: null }
  const community = { id: 'c1', name: 'First', owner_id: 'user-1', description: '', member_count: 2, created_at: created }
  const channel = { id: 'ch1', community_id: 'c1', conversation_id: 'channel-conversation', category_id: null, channel_type: 'text', name: 'garden', description: '', position: 0, read_only: false, created_at: created }
  const root = { id: 'root-1', conversation_id: 'channel-conversation', sender_id: 'user-2', sequence: 1, client_message_id: 'x', content: 'Original question', created_at: created, reply_count: 1 }
  const threadReply = { id: 'reply-1', conversation_id: 'channel-conversation', sender_id: 'user-1', sequence: 2, client_message_id: 'y', thread_root_id: 'root-1', content: 'An answer in the thread', created_at: created }
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 })
    if (path === '/api/v1/auth/me') return json({ user: { id: 'user-2', username: 'chattwo', created_at: created } })
    if (path === '/api/v1/threads?limit=20') return json({ threads: [{ root_id: 'root-1', conversation_id: 'channel-conversation', community_id: 'c1', conversation_name: 'garden', preview: 'Original question', activity_at: created, unread_count: 1 }], next_cursor: null })
    if (path === '/api/v1/communities') return json({ communities: [community] })
    if (path === '/api/v1/conversations?limit=100') return json({ conversations: [] })
    if (path === '/api/v1/notifications?limit=50') return json({ notifications: [notification], unread_count: 1 })
    if (path.endsWith('/channels')) return json({ channels: [channel] })
    if (path.endsWith('/categories')) return json({ categories: [] })
    if (path.endsWith('/messages?limit=50')) return json({ messages: [root], next_before: null, thread_unread: { 'root-1': 1 } })
    if (path.includes('/thread?')) return json({ root, replies: [threadReply], next_before: null, read_sequence: 0, unread_count: 1 })
    if (path.endsWith('/members')) return json({ members: [{ id: 'user-1', username: 'chatone' }, { id: 'user-2', username: 'chattwo' }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return json({ cursors: [] })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/read') && init?.method === 'PUT') return new Response(null, { status: 204 })
    if (path.endsWith('/read-cursor') || path.endsWith('/delivery-cursor')) return json({ cursor: { user_id: 'user-2', sequence: 1 } })
    return json({})
  }))
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Threads' }))
  fireEvent.click(await screen.findByText('Original question'))
  expect(await screen.findByText('An answer in the thread')).toBeInTheDocument()
  expect(screen.getByRole('heading', { name: 'Thread' })).toBeInTheDocument()
})
