import { cleanup, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Message, User } from '../../types'
import { MessageList } from './MessageList'

const me: User = { id: 'me', username: 'bobby', created_at: '2026-11-28T00:00:00Z' }
const hook = (sequence: number, name: string, content: string): Message => ({
  id: `h${sequence}`, conversation_id: 'ch-1', sender_id: null, webhook_name: name, sequence, client_message_id: `c${sequence}`, content,
  created_at: `2026-11-28T10:0${sequence}:00Z`, mentioned_user_ids: [],
})

beforeEach(() => { Element.prototype.scrollIntoView = vi.fn() })
afterEach(() => { cleanup(); vi.restoreAllMocks() })

function list(messages: Message[]) {
  return (
    <MessageList
      user={me} title="alerts" messages={messages} conversationId="ch-1" readPositionAtOpen={null} loading={false}
      olderCursor={null} loadingOlder={false} onLoadOlder={async () => false} profiles={{ me }} reactions={{}} pendingReactions={{}}
      readCursors={{}} deliveryCursors={{}} typingUserId={null} onToggleReaction={vi.fn()} onReply={vi.fn()} onEdit={vi.fn()} onDelete={vi.fn()}
    />
  )
}

it('shows a webhook message under its name with a Bot badge, not as a member or as you', () => {
  render(list([hook(1, 'Deploy bot', 'build 41 passed')]))
  const row = screen.getByText('build 41 passed').closest('article')!
  expect(within(row).getByText('Deploy bot')).toBeInTheDocument()
  expect(within(row).getByText('Bot')).toBeInTheDocument()
  expect(row).not.toHaveClass('own')
  expect(row).not.toHaveTextContent('Member')
})

it('does not merge messages from two different webhooks into one group', () => {
  render(list([hook(1, 'Deploy bot', 'first'), hook(2, 'Monitor', 'second')]))
  expect(screen.getByText('Deploy bot')).toBeInTheDocument()
  expect(screen.getByText('Monitor')).toBeInTheDocument()
})
