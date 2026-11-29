import type { Conversation, User } from '../types'
import { shortId } from './ids'

export const searchShortcut = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘ ⇧ F' : 'Ctrl Shift F'
export const conversationShortcut = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘ K' : 'Ctrl K'

export function displayName(conversation: Conversation, currentUserId: string, profiles: Record<string, User> = {}): string {
  if (conversation.kind === 'group') return conversation.name || `Group conversation · ${conversation.members.length}`
  const peer = conversation.members.find((member) => member !== currentUserId)
  return peer ? profiles[peer]?.username ?? `Direct · ${shortId(peer)}` : 'Direct conversation'
}

export function timeLabel(value: string): string {
  return new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' }).format(new Date(value))
}

/** Merges messages by id and keeps them in sequence order. */
export function mergeBySequence<T extends { id: string; sequence: number }>(current: T[], incoming: T[]): T[] {
  const byId = new Map(current.map((item) => [item.id, item]))
  for (const item of incoming) byId.set(item.id, item)
  return [...byId.values()].sort((a, b) => a.sequence - b.sequence)
}

const MS_PER_DAY = 86_400_000

/** Compact recency label for the conversation list: time today, then weekday, then date. */
export function activityLabel(value: string, now: Date = new Date()): string {
  const at = new Date(value)
  if (Number.isNaN(at.getTime())) return ''
  const startOfDay = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime()
  const days = Math.round((startOfDay(now) - startOfDay(at)) / MS_PER_DAY)
  if (days <= 0) return timeLabel(value)
  if (days === 1) return 'Yesterday'
  if (days < 7) return new Intl.DateTimeFormat(undefined, { weekday: 'short' }).format(at)
  return new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', ...(at.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }) }).format(at)
}

/** Order for the list: newest activity first, ties broken by id to match the server. */
export function byRecentActivity(a: Conversation, b: Conversation): number {
  const delta = Date.parse(b.last_activity_at ?? b.created_at) - Date.parse(a.last_activity_at ?? a.created_at)
  return delta !== 0 ? delta : b.id.localeCompare(a.id)
}

/** "You: hi", "alice: hi" in groups, plain text in direct chats; attachment-only messages say so. */
export function previewLabel(conversation: Conversation, userId: string): string {
  const message = conversation.last_message
  if (!message) return 'No messages yet'
  const body = message.text ?? (message.has_attachments ? 'Sent an attachment' : '')
  if (!body) return 'No messages yet'
  if (message.sender_id === userId) return `You: ${body}`
  return conversation.kind === 'group' ? `${message.sender_username}: ${body}` : body
}
