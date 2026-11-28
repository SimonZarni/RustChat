import { useMemo } from 'react'
import { activityLabel, byRecentActivity, displayName, previewLabel } from '../../lib/format'
import { initial } from '../../lib/ids'
import type { Conversation, User } from '../../types'

type Props = {
  conversations: Conversation[]
  activeId: string | null
  userId: string
  profiles: Record<string, User>
  notificationNames?: Record<string, string>
  presence: Record<string, boolean>
  onSelect: (conversationId: string) => void
  onStart: () => void
}

export function ConversationList({ conversations, activeId, userId, profiles, notificationNames = {}, presence, onSelect, onStart }: Props) {
  const ordered = useMemo(() => [...conversations].sort(byRecentActivity), [conversations])
  return (
    <div className="conversation-list" aria-label="Conversations">
      {conversations.length === 0 ? (
        <div className="sidebar-empty">
          <span className="empty-glyph">◌</span>
          <strong>No conversations yet</strong>
          <span>Start a direct message or bring a group together.</span>
          <button className="outline-button" onClick={onStart}>Start a conversation</button>
        </div>
      ) : ordered.map((conversation) => {
        const online = conversation.kind === 'direct' && conversation.members.some((member) => member !== userId && presence[member])
        const peer = conversation.members.find((member) => member !== userId) ?? ''
        const name = conversation.kind === 'direct' ? profiles[peer]?.username ?? notificationNames[peer] ?? displayName(conversation, userId, profiles) : displayName(conversation, userId, profiles)
        // The open conversation is being read, so it never shows a badge.
        const unread = activeId === conversation.id ? 0 : conversation.unread_count ?? 0
        const when = activityLabel(conversation.last_activity_at ?? conversation.created_at)
        return (
          <button key={conversation.id} className={`conversation-item ${activeId === conversation.id ? 'selected' : ''}`} onClick={() => onSelect(conversation.id)}>
            <span className={`conversation-avatar ${conversation.kind}`}>{conversation.kind === 'group' ? 'G' : initial(name)}</span>
            <span className="conversation-summary">
              <strong>{name}</strong>
              {online && <i className="presence-dot" role="img" aria-label="Online" title="Online" />}
              <span className={unread > 0 ? 'conversation-preview unread' : 'conversation-preview'}>{previewLabel(conversation, userId)}</span>
            </span>
            <span className="conversation-meta">
              {when && <time dateTime={conversation.last_activity_at ?? conversation.created_at}>{when}</time>}
              {unread > 0 && <span className="notification-count unread-badge" role="img" aria-label={`${unread >= 100 ? '99+' : unread} unread ${unread === 1 ? 'message' : 'messages'}`}>{unread > 99 ? '99+' : unread}</span>}
            </span>
          </button>
        )
      })}
    </div>
  )
}
