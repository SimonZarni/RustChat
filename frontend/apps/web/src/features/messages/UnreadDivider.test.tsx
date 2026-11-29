import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message, User } from '../../types'
import { MessageList } from './MessageList'

const me: User = { id: 'me', username: 'bobby', created_at: '2026-11-28T00:00:00Z' }
const peer: User = { id: 'peer', username: 'alice', created_at: '2026-11-28T00:00:00Z' }
const message = (sequence: number, sender: User, extra: Partial<Message> = {}): Message => ({
  id: `m${sequence}`, conversation_id: 'dm-1', sender_id: sender.id, sequence, client_message_id: `c${sequence}`, content: `message ${sequence}`,
  created_at: `2026-11-28T10:0${sequence}:00Z`, mentioned_user_ids: [], ...extra,
})

let scrolled: Element[] = []
beforeEach(() => {
  scrolled = []
  Element.prototype.scrollIntoView = vi.fn(function (this: Element) { scrolled.push(this) })
})
afterEach(() => { cleanup(); vi.restoreAllMocks() })

type Overrides = { messages?: Message[]; readPositionAtOpen?: number | null; conversationId?: string; loading?: boolean }
function list({ messages = [], readPositionAtOpen = null, conversationId = 'dm-1', loading = false }: Overrides) {
  return (
    <MessageList
      user={me} title="alice" messages={messages} conversationId={conversationId} readPositionAtOpen={readPositionAtOpen} loading={loading}
      olderCursor={null} loadingOlder={false} onLoadOlder={async () => false} profiles={{ me, peer }} reactions={{}} pendingReactions={{}}
      readCursors={{}} deliveryCursors={{}} typingUserId={null} onToggleReaction={vi.fn()} onReply={vi.fn()} onEdit={vi.fn()} onDelete={vi.fn()}
    />
  )
}
const divider = () => screen.queryByRole('separator', { name: 'New messages' })

describe('unread divider', () => {
  it('sits above the first message from someone else after the read position', () => {
    render(list({ messages: [message(1, peer), message(2, me), message(3, peer), message(4, peer)], readPositionAtOpen: 2 }))
    const marker = divider()!
    expect(marker).toBeInTheDocument()
    expect(marker.nextElementSibling).toHaveTextContent('message 3')
    expect(screen.getAllByRole('separator', { name: 'New messages' })).toHaveLength(1)
  })

  it('is absent when everything was already read, or the position is unknown', () => {
    const { rerender } = render(list({ messages: [message(1, peer), message(2, peer)], readPositionAtOpen: 2 }))
    expect(divider()).not.toBeInTheDocument()
    rerender(list({ messages: [message(1, peer), message(2, peer)], readPositionAtOpen: null }))
    expect(divider()).not.toBeInTheDocument()
  })

  it('ignores your own messages and deleted ones', () => {
    render(list({ messages: [message(1, peer), message(2, me), message(3, peer, { deleted_at: '2026-11-28T11:00:00Z' }), message(4, peer)], readPositionAtOpen: 1 }))
    expect(divider()!.nextElementSibling).toHaveTextContent('message 4')
  })

  it('stays where it was when more messages arrive', () => {
    const initial = [message(1, peer), message(2, peer)]
    const { rerender } = render(list({ messages: initial, readPositionAtOpen: 1 }))
    rerender(list({ messages: [...initial, message(3, peer)], readPositionAtOpen: 1 }))
    expect(screen.getAllByRole('separator', { name: 'New messages' })).toHaveLength(1)
    expect(divider()!.nextElementSibling).toHaveTextContent('message 2')
  })

  it('is scrolled to once on opening, not on every later message', () => {
    const initial = [message(1, peer), message(2, peer)]
    const { rerender } = render(list({ messages: initial, readPositionAtOpen: 0 }))
    expect(scrolled.filter((element) => element.hasAttribute('data-unread-divider'))).toHaveLength(1)
    rerender(list({ messages: [...initial, message(3, peer)], readPositionAtOpen: 0 }))
    expect(scrolled.filter((element) => element.hasAttribute('data-unread-divider'))).toHaveLength(1)
  })

  it('is scrolled to again the next time the conversation is opened', () => {
    const messages = [message(1, peer), message(2, peer)]
    const { rerender } = render(list({ messages, readPositionAtOpen: 0 }))
    rerender(list({ messages: [], loading: true, readPositionAtOpen: null }))
    rerender(list({ messages, readPositionAtOpen: 1 }))
    expect(scrolled.filter((element) => element.hasAttribute('data-unread-divider'))).toHaveLength(2)
  })
})
