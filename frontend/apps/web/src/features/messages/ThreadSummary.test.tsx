import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message, User } from '../../types'
import { MessageList } from './MessageList'

const me: User = { id: 'me', username: 'bobby', created_at: '2026-11-28T00:00:00Z' }
const root = (replyCount: number, lastReplyAt: string | null = '2026-11-28T10:05:00Z'): Message => ({
  id: 'root', conversation_id: 'ch-1', sender_id: 'me', sequence: 1, client_message_id: 'c1', content: 'Should we ship Friday?',
  created_at: '2026-11-28T10:00:00Z', mentioned_user_ids: [], reply_count: replyCount, last_reply_at: lastReplyAt,
})

beforeEach(() => { Element.prototype.scrollIntoView = vi.fn() })
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals() })

function list(messages: Message[], extra: { onThread?: (message: Message) => void; threadUnread?: Record<string, number> } = {}) {
  return (
    <MessageList
      user={me} title="general" messages={messages} conversationId="ch-1" readPositionAtOpen={null} loading={false}
      olderCursor={null} loadingOlder={false} onLoadOlder={async () => false} profiles={{ me }} reactions={{}} pendingReactions={{}}
      readCursors={{}} deliveryCursors={{}} typingUserId={null} onToggleReaction={vi.fn()} onReply={vi.fn()} onEdit={vi.fn()} onDelete={vi.fn()}
      {...extra}
    />
  )
}

it('shows how many replies a message has and opens its thread', () => {
  const onThread = vi.fn()
  render(list([root(3)], { onThread }))
  const link = screen.getByRole('button', { name: /3 replies/ })
  expect(link).toHaveTextContent('last reply')
  fireEvent.click(link)
  expect(onThread).toHaveBeenCalledWith(expect.objectContaining({ id: 'root' }))
})

it('uses the singular for one reply and shows nothing for none', () => {
  const { rerender } = render(list([root(1)], { onThread: vi.fn() }))
  expect(screen.getByRole('button', { name: /1 reply/ })).toBeInTheDocument()
  rerender(list([root(0, null)], { onThread: vi.fn() }))
  expect(screen.queryByRole('button', { name: /repl(y|ies)/ })).not.toBeInTheDocument()
})

it('flags unread replies in a followed thread', () => {
  const { rerender } = render(list([root(4)], { onThread: vi.fn(), threadUnread: { root: 2 } }))
  expect(screen.getByRole('button', { name: /4 replies/ })).toHaveTextContent('2 new')
  rerender(list([root(4)], { onThread: vi.fn(), threadUnread: {} }))
  expect(screen.getByRole('button', { name: /4 replies/ })).not.toHaveTextContent('new')
})

it('offers no thread link where threads are not supported', () => {
  render(list([root(3)]))
  expect(screen.queryByRole('button', { name: /3 replies/ })).not.toBeInTheDocument()
  expect(screen.getByText('Should we ship Friday?')).toBeInTheDocument()
})


it('shows a useful error when a download cannot be started', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { message: 'File unavailable' } }), { status: 404 })))
  const message = { ...root(0), attachments: [{ id: 'file-1', message_id: 'root', file_name: 'notes.txt', media_type: 'text/plain', byte_size: 12, created_at: '' }] }
  render(list([message]))
  fireEvent.click(screen.getByRole('button', { name: 'Download notes.txt' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('File unavailable')
  expect(screen.getByRole('alert')).toHaveTextContent('Try again')
})


it('explains where to find the download progress after a link is issued', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ download_url: 'https://storage.test/file' }), { status: 200 })))
  const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})
  const message = { ...root(0), attachments: [{ id: 'file-1', message_id: 'root', file_name: 'notes.txt', media_type: 'text/plain', byte_size: 12, created_at: '' }] }
  render(list([message]))
  fireEvent.click(screen.getByRole('button', { name: 'Download notes.txt' }))
  expect(await screen.findByRole('status')).toHaveTextContent('Check your browser downloads')
  expect(click).toHaveBeenCalledOnce()
})
