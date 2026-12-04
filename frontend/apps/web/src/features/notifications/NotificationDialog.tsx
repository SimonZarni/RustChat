import type { Notification } from './useNotifications'
import { Dialog } from '../../components/Dialog'

export function NotificationDialog({
  items, unreadCount, onClose, onRead, onReadAll, onOpenConversation, onOpenFriends, onOpenCommunity,
}: {
  items: Notification[]; unreadCount: number; onClose: () => void; onRead: (id: string) => Promise<void>
  onReadAll: () => Promise<void>; onOpenConversation: (id: string, kind: Notification['kind'], communityId: string | null, threadRootId?: string | null) => void; onOpenFriends: () => void; onOpenCommunity: (id: string) => void
}) {
  return <Dialog className="notification-dialog" titleId="notifications-title" closeLabel="Close notifications" onClose={onClose} closeOnBackdrop>
      <p className="eyebrow">YOUR INBOX</p>
      <div className="notification-heading"><h2 id="notifications-title">Notifications</h2><button className="text-button" disabled={!unreadCount} onClick={() => void onReadAll()}>Mark all read</button></div>
      {items.length === 0 ? <p className="notification-empty">You’re all caught up.</p> : <div className="notification-list">
        {items.map((item) => {
          const actor = item.actor_username ? `@${item.actor_username}` : item.actor_webhook_name ? `${item.actor_webhook_name} (webhook)` : 'Someone'
          const description = item.kind === 'missed_call' ? 'called you — missed call' : item.kind === 'direct_message' ? 'sent you a message' : item.kind === 'mention' ? 'mentioned you' : item.kind === 'thread_reply' ? 'replied in a thread you follow' : item.kind === 'friend_request' ? 'sent you a friend request' : item.event_type === 'member_joined' ? 'joined your community' : item.event_type === 'member_left' ? 'left your community' : item.event_type === 'member_removed' ? 'removed a community member' : item.event_type === 'channel_created' ? 'created a channel' : item.event_type === 'channel_updated' ? 'updated a channel' : 'deleted a channel'
          return <button className={`notification-row ${item.read_at ? '' : 'unread'}`} key={item.id} onClick={() => {
            void onRead(item.id)
            if (item.conversation_id) { onClose(); onOpenConversation(item.conversation_id, item.kind, item.community_id, item.thread_root_id) }
            else if (item.community_id) { onClose(); onOpenCommunity(item.community_id) }
            else { onClose(); onOpenFriends() }
          }}>
            <span className="notification-dot" aria-hidden="true" />
            <span className="notification-copy"><strong>{actor}</strong> {description}<time>{new Date(item.created_at).toLocaleString()}</time></span>
          </button>
        })}
      </div>}
  </Dialog>
}
