import { cleanup, configure, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import App from './App'

configure({ asyncUtilTimeout: 5000 })

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.history.replaceState({}, '', '/') })

const now = '2026-11-28T10:00:00Z'
const user = { id: 'me', username: 'bobby', created_at: now }
const conversation = { id: 'conversation-1', kind: 'direct', created_by: 'peer', created_at: now, members: ['peer', 'me'] }
const message = (sequence: number, content: string) => ({
  id: `message-${sequence}`, conversation_id: conversation.id, sender_id: 'peer', sequence, client_message_id: `client-${sequence}`,
  content, created_at: `2026-11-${String(10 + Math.floor(sequence / 40)).padStart(2, '0')}T10:00:00Z`, mentioned_user_ids: [],
})

/** Three pages of history; the searched message sits on the oldest one. */
function setup({ deleted = false }: { deleted?: boolean } = {}) {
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
  const page = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, index) => message(from + index, `filler message ${from + index}`))
  // Small pages keep this fast; the client does not depend on the server returning 50 at a time.
  const target = { ...message(3, 'the harbour meeting notes'), id: 'message-target' }
  const newest = page(11, 15)
  const middle = page(6, 10)
  const oldest = [...page(1, 2), target, ...page(4, 5)]
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
    if (path === '/api/v1/auth/me') return reply({ user })
    if (path === '/api/v1/communities') return reply({ communities: [] })
    if (path === '/api/v1/notifications?limit=50') return reply({ notifications: [], unread_count: 0 })
    if (path === '/api/v1/conversations?limit=100') return reply({ conversations: [conversation] })
    if (path === '/api/v1/conversations/conversation-1') return reply({ conversation })
    if (path === '/api/v1/voice-calls') return reply({ calls: [] })
    if (path.startsWith('/api/v1/conversations/conversation-1/voice-calls')) return reply({ calls: [], next_cursor: null })
    if (path.startsWith('/api/v1/search/messages')) {
      return reply({ results: [{
        message_id: 'message-target', conversation_id: conversation.id, conversation_kind: 'direct', conversation_name: null, channel: null, sequence: 3,
        sender_id: 'peer', sender_username: 'alice', created_at: '2026-11-10T10:00:00Z', edited_at: null, snippet: 'the harbour meeting notes',
      }], next_cursor: null })
    }
    if (path === '/api/v1/conversations/conversation-1/messages?limit=50') return reply({ messages: newest, next_before: 11 })
    if (path === '/api/v1/conversations/conversation-1/messages?before_sequence=11&limit=50') return reply({ messages: middle, next_before: 6 })
    if (path === '/api/v1/conversations/conversation-1/messages?before_sequence=6&limit=50') return reply({ messages: deleted ? oldest.filter((item) => item.id !== 'message-target') : oldest, next_before: null })
    if (path.endsWith('/members')) return reply({ members: [user, { id: 'peer', username: 'alice', created_at: now }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return reply({ cursors: [] })
    if (path.endsWith('/reactions') || path.includes('/reactions?')) return reply({ reactions: [] })
    return reply({})
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  return fetchMock
}

async function searchFor(text: string) {
  fireEvent.click(await screen.findByRole('button', { name: 'Search messages' }))
  const dialog = await screen.findByRole('dialog', { name: 'Search messages' })
  fireEvent.change(within(dialog).getByLabelText('Search text'), { target: { value: text } })
  return dialog
}

it('opens a result by paging back through history until the message is found, then highlights it', async () => {
  setup()
  await screen.findByText('filler message 15')
  expect(screen.queryByText('the harbour meeting notes')).not.toBeInTheDocument()
  const dialog = await searchFor('harbour')
  fireEvent.click(await within(dialog).findByRole('button', { name: /harbour meeting notes/ }))
  // The dialog closes, and the message two pages back appears and is marked.
  const row = (await screen.findByText('the harbour meeting notes', { selector: '.message-content *' })).closest('article')!
  await waitFor(() => expect(row).toHaveClass('search-hit'))
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  expect(row.dataset.messageId).toBe('message-target')
}, 20_000)

it('says so when the message has been deleted since the search', async () => {
  setup({ deleted: true })
  await screen.findByText('filler message 15')
  const dialog = await searchFor('harbour')
  fireEvent.click(await within(dialog).findByRole('button', { name: /harbour meeting notes/ }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not find that message in the conversation')
  expect(document.querySelector('.search-hit')).toBeNull()
}, 20_000)

it('opens search from the keyboard shortcut', async () => {
  setup()
  await screen.findByText('filler message 15')
  fireEvent.keyDown(window, { key: 'F', ctrlKey: true, shiftKey: true })
  expect(await screen.findByRole('dialog', { name: 'Search messages' })).toBeInTheDocument()
  expect(screen.getByLabelText('Search text')).toHaveFocus()
})
