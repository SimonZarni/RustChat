import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { DialogProvider } from '../../components/Dialogs'
import type { ConversationState } from './useConversation'
import { ThreadPanel } from './ThreadPanel'

beforeEach(() => { localStorage.clear(); sessionStorage.clear() })
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const root = { id: 'root', conversation_id: 'channel', sender_id: 'me', sequence: 1, client_message_id: 'root-client', content: 'Root message', created_at: '2026-11-30T00:00:00Z' }
const me = { id: 'me', username: 'me', created_at: root.created_at }
function fakeConversation() {
  return { activeMessages: [], profiles: {}, members: [], reactions: {}, pendingReactions: {}, replaceReactionsForMessages: vi.fn(), refreshThreadRoot: vi.fn(), setViewedThread: vi.fn(), clearThreadUnread: vi.fn(), toggleReaction: vi.fn(), edit: vi.fn(), remove: vi.fn() } as unknown as ConversationState
}
const reply = (sequence: number, content: string) => ({ id: `reply-${sequence}`, conversation_id: 'channel', sender_id: 'peer', sequence, client_message_id: `c${sequence}`, thread_root_id: 'root', content, created_at: '2026-11-30T00:01:00Z' })
function panel(conversation = fakeConversation(), onClose = vi.fn(), readOnly = false) {
  return render(<DialogProvider><ThreadPanel user={me} conversationId="channel" rootId="root" communityId="community" readOnly={readOnly} conversation={conversation} onClose={onClose} /></DialogProvider>)
}
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
function draftServer() {
  let content = '', revision = 0, replyId: string | null = null
  return (init?: RequestInit) => {
    if (init?.method === 'PUT') { const body = JSON.parse(String(init.body)); content = body.content; replyId = body.reply_to_message_id ?? null; revision++ }
    return json({ content, revision, reply_to_message_id: replyId })
  }
}

it('loads the page containing an older pinned thread reply', async () => {
  const olderReply = reply(2, 'Pinned older reply')
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/thread?')) return json({ root, replies: path.includes('before_sequence=3') ? [olderReply] : [reply(100, 'Recent reply')], next_before: null, read_sequence: 0, following: true })
    return json({ reactions: [] })
  })
  vi.stubGlobal('fetch', fetchMock)
  const conversation = fakeConversation()
  render(<DialogProvider><ThreadPanel user={me} conversationId="channel" rootId="root" conversation={conversation} readOnly={false} onClose={vi.fn()} jump={{ id: 'reply-2', sequence: 2 }} /></DialogProvider>)
  expect(await screen.findByText('Pinned older reply')).toBeInTheDocument()
  expect(screen.queryByText('Recent reply')).not.toBeInTheDocument()
  expect(conversation.setViewedThread).not.toHaveBeenCalledWith('root')
  expect(fetchMock.mock.calls.some(([path]) => String(path).endsWith('/thread/read'))).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Jump to latest' }))
  expect(await screen.findByText('Recent reply')).toBeInTheDocument()
  await waitFor(() => expect(conversation.setViewedThread).toHaveBeenCalledWith('root'))
  expect(screen.queryByText('Pinned older reply')).not.toBeInTheDocument()
})

it('reports a pinned thread reply that became unavailable', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/thread?')) return json({ root, replies: path.includes('before_sequence=3') ? [] : [reply(100, 'Recent reply')], next_before: null, read_sequence: null })
    return json({ reactions: [] })
  }))
  render(<DialogProvider><ThreadPanel user={me} conversationId="channel" rootId="root" conversation={fakeConversation()} readOnly={false} onClose={vi.fn()} jump={{ id: 'reply-2', sequence: 2 }} /></DialogProvider>)
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not find that reply')
  expect(screen.getByRole('button', { name: 'Retry' })).toBeInTheDocument()
})

it('loads a thread and sends a reply without adding it to the channel', async () => {
  let replies: object[] = []
  const draft = draftServer()
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.includes('/draft')) return draft(init)
    if (path.includes('/thread?')) return json({ root, replies, next_before: null, read_sequence: 0 })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/thread/read')) return json({ sequence: 2 })
    if (path.endsWith('/messages') && init?.method === 'POST') {
      const body = JSON.parse(String(init.body))
      replies = [{ id: 'reply', conversation_id: 'channel', sender_id: 'me', sequence: 2, client_message_id: body.client_message_id, thread_root_id: body.thread_root_id, content: body.content, created_at: '2026-11-30T00:00:01Z' }]
      return json({ message: replies[0] }, 201)
    }
    return json({})
  })
  vi.stubGlobal('fetch', fetchMock)
  const close = vi.fn()
  panel(fakeConversation(), close)
  expect(await screen.findByText('Root message')).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('Write a message'), { target: { value: 'Thread reply' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  expect(await screen.findByText('Thread reply')).toBeInTheDocument()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/conversations/channel/messages', expect.objectContaining({ method: 'POST', body: expect.stringContaining('"thread_root_id":"root"') })))
  fireEvent.keyDown(window, { key: 'Escape' })
  expect(close).toHaveBeenCalledOnce()
})

it('marks the thread read, clears its unread flag and tells the hook it is being viewed', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/thread?')) return json({ root, replies: [reply(2, 'First answer'), reply(3, 'Second answer')], next_before: null, read_sequence: 0, unread_count: 2 })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    return json({ sequence: 3 })
  })
  vi.stubGlobal('fetch', fetchMock)
  const conversation = fakeConversation()
  const view = panel(conversation)
  expect(await screen.findByText('Second answer')).toBeInTheDocument()
  expect(conversation.setViewedThread).toHaveBeenCalledWith('root')
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/conversations/channel/messages/root/thread/read', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ sequence: 3 }) })))
  await waitFor(() => expect(conversation.clearThreadUnread).toHaveBeenCalledWith('root'))
  view.unmount()
  expect(conversation.setViewedThread).toHaveBeenLastCalledWith(null)
})

it('moves focus into the thread and returns it to the opener when closed with Escape', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).includes('/thread?')
    ? json({ root, replies: [], next_before: null, read_sequence: null })
    : json({ reactions: [] })))
  const opener = document.createElement('button')
  opener.textContent = 'Open thread'
  document.body.append(opener)
  opener.focus()
  const close = vi.fn()
  const view = panel(fakeConversation(), close)
  expect(screen.getByRole('heading', { name: 'Thread' })).toHaveFocus()
  fireEvent.keyDown(window, { key: 'Escape' })
  expect(close).toHaveBeenCalledOnce()
  view.unmount()
  expect(opener).toHaveFocus()
  opener.remove()
})

it('reports a thread that cannot be loaded, disables replying and retries on request', async () => {
  let failing = true
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/thread?')) return failing
      ? json({ error: { message: 'Not found' } }, 404)
      : json({ root, replies: [], next_before: null, read_sequence: null })
    return json({ reactions: [] })
  }))
  panel()
  expect(await screen.findByRole('alert')).toHaveTextContent('Not found')
  expect(screen.getByLabelText('Write a message')).toBeDisabled()
  failing = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('Root message')).toBeInTheDocument()
  await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument())
})

it('keeps the typed reply for a retry when sending fails, reusing the same client id', async () => {
  const sent: string[] = []
  let failing = true
  const draft = draftServer()
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.includes('/draft')) return draft(init)
    if (path.includes('/thread?')) return json({ root, replies: [], next_before: null, read_sequence: null })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (init?.method === 'POST') {
      sent.push(JSON.parse(String(init.body)).client_message_id)
      return failing ? json({ error: { message: 'Network down' } }, 503) : json({ message: reply(2, 'Retry me') }, 201)
    }
    return json({ sequence: 2 })
  }))
  panel()
  await screen.findByText('Root message')
  const box = screen.getByLabelText('Write a message')
  fireEvent.change(box, { target: { value: 'Retry me' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  expect(await screen.findByText('Network down')).toBeInTheDocument()
  expect(box).toHaveValue('Retry me')
  failing = false
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(sent).toHaveLength(2))
  expect(sent[0]).toBe(sent[1])
})

it('cannot send replies in a read-only channel', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).includes('/thread?')
    ? json({ root, replies: [], next_before: null, read_sequence: null })
    : json({ reactions: [] })))
  panel(fakeConversation(), vi.fn(), true)
  await screen.findByText('Root message')
  expect(screen.getByLabelText('Write a message')).toBeDisabled()
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled()
})

it('updates following and leaves it unchanged on failure', async () => {
  let fail = false
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    if (String(input).includes('/thread?')) return json({ root, replies: [], next_before: null, read_sequence: null, following: false })
    if (String(input).endsWith('/thread/follow')) return fail ? json({ error: { message: 'Failed' } }, 503) : new Response(null, { status: 204 })
    return json({ reactions: [] })
  })
  vi.stubGlobal('fetch', fetchMock)
  panel()
  await screen.findByText('Root message')
  fireEvent.click(screen.getByRole('button', { name: 'Follow' }))
  await screen.findByRole('button', { name: 'Unfollow' })
  fail = true
  fireEvent.click(screen.getByRole('button', { name: 'Unfollow' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('Failed')
  expect(screen.getByRole('button', { name: 'Unfollow' })).toBeEnabled()
})


it('sends the selected channel sharing option with a thread reply', async () => {
  const draft = draftServer()
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.includes('/draft')) return draft(init)
    if (path.includes('/thread?')) return json({ root, replies: [], next_before: null, read_sequence: null })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (init?.method === 'POST') return json({ message: reply(2, 'Shared') }, 201)
    return json({ sequence: 2 })
  })
  vi.stubGlobal('fetch', fetchMock)
  panel()
  await screen.findByText('Root message')
  fireEvent.click(screen.getByLabelText('Also send to channel'))
  fireEvent.change(screen.getByLabelText('Write a message'), { target: { value: 'Shared' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/conversations/channel/messages', expect.objectContaining({ method: 'POST', body: expect.stringContaining('"also_in_channel":true') })))
})


it('announces read and unfollow changes for the threads inbox', async () => {
  const changed = vi.fn()
  window.addEventListener('rustchat:thread-inbox-updated', changed)
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path.includes('/thread?')) return json({ root, replies: [reply(2, 'Answer')], next_before: null, read_sequence: 0, following: true })
    if (path.includes('/reactions?')) return json({ reactions: [] })
    if (path.endsWith('/thread/follow')) return new Response(null, { status: 204 })
    return json({ sequence: 2 })
  }))
  panel()
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(1))
  fireEvent.click(screen.getByRole('button', { name: 'Unfollow' }))
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(2))
  window.removeEventListener('rustchat:thread-inbox-updated', changed)
})
