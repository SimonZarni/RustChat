import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Conversation, User } from '../../types'
import { ConversationList } from './ConversationList'

afterEach(cleanup)

const me: User = { id: 'me', username: 'me', created_at: '2026-01-01T00:00:00Z' }
const profiles: Record<string, User> = {
  me,
  ann: { id: 'ann', username: 'ann', created_at: '2026-01-01T00:00:00Z' },
  bo: { id: 'bo', username: 'bo', created_at: '2026-01-01T00:00:00Z' },
}
const recent = new Date(Date.now() - 60_000).toISOString()
const older = new Date(Date.now() - 3 * 86_400_000).toISOString()
const conversation = (extra: Partial<Conversation> & { id: string }): Conversation => ({
  kind: 'direct', created_by: 'me', created_at: '2026-01-01T00:00:00Z', members: ['me', 'ann'], ...extra,
})

function renderList(conversations: Conversation[], activeId: string | null = null, onSelect = vi.fn()) {
  render(<ConversationList conversations={conversations} activeId={activeId} userId="me" profiles={profiles} presence={{}} onSelect={onSelect} onStart={vi.fn()} />)
  return onSelect
}

describe('ConversationList', () => {
  it('orders by recent activity regardless of creation order', () => {
    renderList([
      conversation({ id: 'old-activity', members: ['me', 'ann'], last_activity_at: older }),
      conversation({ id: 'new-activity', members: ['me', 'bo'], created_at: '2025-01-01T00:00:00Z', last_activity_at: recent }),
    ])
    const names = screen.getAllByRole('button').map((button) => within(button).getByText(/^(ann|bo)$/).textContent)
    expect(names).toEqual(['bo', 'ann'])
  })

  it('shows the latest message with its sender and an accessible unread badge', () => {
    renderList([
      conversation({ id: 'dm', last_activity_at: recent, unread_count: 3, last_message: { sender_id: 'ann', sender_username: 'ann', sequence: 4, created_at: recent, text: 'see you at 5', has_attachments: false } }),
      conversation({ id: 'group', kind: 'group', name: 'Team', members: ['me', 'ann', 'bo'], last_activity_at: older, unread_count: 1, last_message: { sender_id: 'bo', sender_username: 'bo', sequence: 2, created_at: older, text: 'ship it', has_attachments: false } }),
      conversation({ id: 'mine', members: ['me', 'bo'], last_activity_at: older, last_message: { sender_id: 'me', sender_username: 'me', sequence: 1, created_at: older, text: 'thanks', has_attachments: false } }),
    ])
    expect(screen.getByText('see you at 5')).toBeInTheDocument()
    expect(screen.getByText('bo: ship it')).toBeInTheDocument()
    expect(screen.getByText('You: thanks')).toBeInTheDocument()
    expect(screen.getByRole('img', { name: '3 unread messages' })).toHaveTextContent('3')
    expect(screen.getByRole('img', { name: '1 unread message' })).toBeInTheDocument()
    expect(screen.getAllByRole('img', { name: /unread/ })).toHaveLength(2)
  })

  it('describes attachment-only messages without exposing file details', () => {
    renderList([conversation({ id: 'dm', last_activity_at: recent, last_message: { sender_id: 'ann', sender_username: 'ann', sequence: 1, created_at: recent, text: null, has_attachments: true } })])
    expect(screen.getByText('Sent an attachment')).toBeInTheDocument()
  })

  it('says so when there are no messages and tolerates servers without activity fields', () => {
    renderList([conversation({ id: 'empty' })])
    expect(screen.getByText('No messages yet')).toBeInTheDocument()
    expect(screen.queryByRole('img', { name: /unread/ })).not.toBeInTheDocument()
  })

  it('caps the badge text and hides it for the open conversation', () => {
    renderList([
      conversation({ id: 'busy', members: ['me', 'bo'], last_activity_at: recent, unread_count: 100 }),
      conversation({ id: 'open', last_activity_at: older, unread_count: 7 }),
    ], 'open')
    expect(screen.getByRole('img', { name: '99+ unread messages' })).toHaveTextContent('99+')
    expect(screen.queryByRole('img', { name: '7 unread messages' })).not.toBeInTheDocument()
  })

  it('selects a conversation when it is clicked', () => {
    const onSelect = renderList([conversation({ id: 'dm', last_activity_at: recent })])
    fireEvent.click(screen.getAllByRole('button')[0]!)
    expect(onSelect).toHaveBeenCalledWith('dm')
  })
})
