import { cleanup, configure, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import App from './App'

vi.mock('./features/voice/VoiceRoomDialog', () => ({ VoiceRoomDialog: ({ target, onClose }: { target: { title: string; autoJoin?: boolean }; onClose: () => void }) => <div role="dialog" aria-label="Voice room"><span>{target.title} {target.autoJoin ? 'joining' : 'ready'}</span><button onClick={onClose}>Close voice</button></div> }))

configure({ asyncUtilTimeout: 5000 })

afterEach(() => { cleanup(); vi.unstubAllGlobals(); window.history.replaceState({}, '', '/') })

function setup(incoming: boolean, history = false) {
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
  const user = { id: 'me', username: 'bobby', created_at: '2026-11-28T00:00:00Z' }
  const conversation = { id: 'conversation-1', kind: 'direct', created_by: 'peer', created_at: user.created_at, members: ['peer', 'me'] }
  const invitation = { id: 'call-1', conversation_id: conversation.id, caller_id: 'peer', caller_username: 'alice', response: 'pending', created_at: user.created_at, expires_at: new Date(Date.now() + 45_000).toISOString() }
  let pending = incoming
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
    if (path === '/api/v1/auth/me') return json({ user })
    if (path === '/api/v1/communities') return json({ communities: [] })
    if (path === '/api/v1/notifications?limit=50') return json({ notifications: [], unread_count: 0 })
    if (path === '/api/v1/conversations?limit=100') return json({ conversations: [conversation] })
    if (path === '/api/v1/conversations/conversation-1') return json({ conversation })
    if (path === '/api/v1/voice-calls') return json({ calls: pending ? [invitation] : [] })
    if (path === '/api/v1/voice-calls/call-1/response' && init?.method === 'POST') { pending = false; return json({ conversation_id: conversation.id }) }
    if (path === '/api/v1/conversations/conversation-1/voice-calls' && init?.method === 'POST') return json({ id: 'outgoing-1' }, 201)
    if (path === '/api/v1/conversations/conversation-1/voice-calls') return json({ calls: history ? [{ id: 'old-call', caller_id: 'peer', caller_username: 'alice', status: 'missed', created_at: user.created_at }] : [] })
    if (path === '/api/v1/voice-calls/outgoing-1' && init?.method === 'DELETE') return new Response(null, { status: 204 })
    if (path.endsWith('/messages?limit=50')) return json({ messages: [], next_before: null })
    if (path.endsWith('/members')) return json({ members: [user, { id: 'peer', username: 'alice', created_at: user.created_at }] })
    if (path.endsWith('/read-cursors') || path.endsWith('/delivery-cursors')) return json({ cursors: [] })
    return json({})
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<App />)
  return fetchMock
}

it('accepts an incoming call and opens its voice room', async () => {
  const fetchMock = setup(true)
  fireEvent.click(await screen.findByRole('button', { name: 'Accept call' }))
  expect(await screen.findByRole('dialog', { name: 'Voice room' })).toHaveTextContent('alice joining')
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/voice-calls/call-1/response', expect.objectContaining({ method: 'POST', body: JSON.stringify({ response: 'accepted' }) }))
})

it('starts a call and cancels the ringing invitation when closed', async () => {
  const fetchMock = setup(false)
  fireEvent.click(await screen.findByRole('button', { name: 'Start voice call' }))
  expect(await screen.findByRole('dialog', { name: 'Voice room' })).toHaveTextContent('joining')
  fireEvent.click(screen.getByRole('button', { name: 'Close voice' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/voice-calls/outgoing-1', expect.objectContaining({ method: 'DELETE' })))
})

it('opens an incoming call from a background notification', async () => {
  window.history.replaceState({}, '', '/?voice_call=call-1')
  const fetchMock = setup(true)
  expect(await screen.findByRole('button', { name: 'Accept call' })).toBeInTheDocument()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/conversations/conversation-1', expect.anything()))
  await waitFor(() => expect(window.location.search).toBe(''))
})

it('reports a call that is no longer available from a background notification', async () => {
  window.history.replaceState({}, '', '/?voice_call=call-1')
  setup(false)
  expect(await screen.findByText('This call is no longer available.')).toBeInTheDocument()
})

it('shows call history in the conversation', async () => {
  setup(false, true)
  expect(await screen.findByText('Missed voice call')).toBeInTheDocument()
})
