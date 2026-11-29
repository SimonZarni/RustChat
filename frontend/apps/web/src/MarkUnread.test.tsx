import { cleanup, configure, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import App from './App'

configure({ asyncUtilTimeout: 5000 })

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.history.replaceState({}, '', '/') })

const now = '2026-11-28T10:00:00Z'
const user = { id: 'me', username: 'bobby', created_at: now }
const conversation = { id: 'conversation-1', kind: 'direct', created_by: 'peer', created_at: now, members: ['peer', 'me'] }
const message = (sequence: number) => ({
  id: `message-${sequence}`, conversation_id: conversation.id, sender_id: 'peer', sequence, client_message_id: `client-${sequence}`,
  content: `message number ${sequence}`, created_at: `2026-11-28T10:0${sequence}:00Z`, mentioned_user_ids: [],
})

function setup(rewindStatus = 200) {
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
  vi.stubGlobal('AudioContext', undefined)
  const messages = [message(1), message(2), message(3), message(4)]
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
    if (path === '/api/v1/auth/me') return reply({ user })
    if (path === '/api/v1/communities') return reply({ communities: [] })
    if (path === '/api/v1/notifications?limit=50') return reply({ notifications: [], unread_count: 0 })
    if (path === '/api/v1/conversations?limit=100') return reply({ conversations: [conversation] })
    if (path === '/api/v1/voice-calls') return reply({ calls: [] })
    if (path.startsWith('/api/v1/conversations/conversation-1/voice-calls')) return reply({ calls: [], next_cursor: null })
    if (path === '/api/v1/conversations/conversation-1/messages?limit=50') return reply({ messages: [...messages].reverse(), next_before: null })
    if (path.endsWith('/members')) return reply({ members: [user, { id: 'peer', username: 'alice', created_at: now }] })
    if (path.endsWith('/read-cursors')) return reply({ cursors: [{ user_id: 'me', sequence: 0, updated_at: now }] })
    if (path.endsWith('/delivery-cursors')) return reply({ cursors: [] })
    if (path.includes('/reactions')) return reply({ reactions: [] })
    if (path.endsWith('/read-cursor') && init?.method === 'PUT') return reply({ cursor: { user_id: 'me', sequence: 4, updated_at: now } })
    if (path.endsWith('/read-cursor/rewind') && init?.method === 'POST') {
      return rewindStatus === 200 ? reply({ cursor: { user_id: 'me', sequence: JSON.parse(String(init.body)).sequence, updated_at: now } }) : reply({ error: { code: 'INTERNAL', message: 'Could not mark as unread right now.' } }, rewindStatus)
    }
    return reply({})
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  return fetchMock
}

const rewindCalls = (fetchMock: ReturnType<typeof setup>) => fetchMock.mock.calls.filter(([input]) => String(input).endsWith('/read-cursor/rewind'))

it('marks the conversation unread from a message, closes it and does not read it again', async () => {
  const fetchMock = setup()
  const row = (await screen.findByText('message number 3')).closest('article')!
  // Opening the conversation read everything.
  await waitFor(() => expect(fetchMock.mock.calls.some(([input, init]) => String(input).endsWith('/read-cursor') && init?.method === 'PUT')).toBe(true))
  fireEvent.click(within(row).getByRole('button', { name: 'More actions' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Mark unread from here' }))
  // The position moves to just before message 3, and the conversation closes so its badge can show.
  await waitFor(() => expect(rewindCalls(fetchMock)).toHaveLength(1))
  expect(JSON.parse(String(rewindCalls(fetchMock)[0]?.[1]?.body))).toEqual({ sequence: 2 })
  expect(await screen.findByRole('heading', { name: 'Your messages' })).toBeInTheDocument()
  expect(screen.queryByText('message number 3')).not.toBeInTheDocument()
}, 20_000)

it('keeps the conversation open and reports the problem when the server refuses', async () => {
  const fetchMock = setup(500)
  const row = (await screen.findByText('message number 2')).closest('article')!
  fireEvent.click(within(row).getByRole('button', { name: 'More actions' }))
  fireEvent.click(screen.getByRole('menuitem', { name: 'Mark unread from here' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not mark as unread right now.')
  expect(rewindCalls(fetchMock)).toHaveLength(1)
  expect(screen.getByText('message number 2')).toBeInTheDocument()
}, 20_000)
