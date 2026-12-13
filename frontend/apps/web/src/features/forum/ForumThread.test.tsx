import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import '@testing-library/jest-dom/vitest'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogProvider } from '../../components/Dialogs'
import { ThreadPanel } from '../messages/ThreadPanel'
import type { ConversationState } from '../messages/useConversation'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const root = { id: 'root', conversation_id: 'forum', sender_id: 'me', sequence: 1, client_message_id: 'root-client', content: 'Root message', created_at: '2026-12-13T00:00:00Z' }
const me = { id: 'me', username: 'me', created_at: root.created_at }
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })
const conversation = { activeMessages: [], profiles: {}, members: [], reactions: {}, pendingReactions: {}, replaceReactionsForMessages: vi.fn(), refreshThreadRoot: vi.fn(), setViewedThread: vi.fn(), clearThreadUnread: vi.fn() } as unknown as ConversationState

function serve(canClose: boolean) {
  let closed = false
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.endsWith('/closed')) { closed = JSON.parse(String(init?.body)).closed; return new Response(null, { status: 204 }) }
    if (path.includes('/posts/')) return json({ post: { message: root, title: 'How to install', closed, can_close: canClose, last_activity_at: root.created_at, unread_count: 0 } })
    if (path.includes('/thread?')) return json({ root, replies: [], next_before: null, read_sequence: null })
    if (path.includes('/draft')) return json({ content: '', revision: 0 })
    return json({ reactions: [] })
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogProvider><ThreadPanel user={me} conversationId="forum" rootId="root" communityId="community" forumChannelId="help" readOnly={false} conversation={conversation} onClose={vi.fn()} /></DialogProvider>)
  return fetchMock
}

it('shows the title, and closes and reopens the post', async () => {
  const fetchMock = serve(true)
  expect(await screen.findByRole('heading', { name: 'How to install' })).toBeInTheDocument()
  expect(screen.queryByLabelText('Also send to channel')).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Close to replies' }))
  expect(await screen.findByText('This post is closed to new replies.')).toBeInTheDocument()
  expect(screen.getByLabelText('Write a message')).toBeDisabled()
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/channels/help/posts/root/closed', expect.objectContaining({ method: 'PUT' }))
  fireEvent.click(screen.getByRole('button', { name: 'Reopen' }))
  await waitFor(() => expect(screen.queryByText('This post is closed to new replies.')).not.toBeInTheDocument())
})

it('offers no close button to someone who may not use it', async () => {
  serve(false)
  expect(await screen.findByRole('heading', { name: 'How to install' })).toBeInTheDocument()
  expect(screen.queryByRole('button', { name: 'Close to replies' })).not.toBeInTheDocument()
})
