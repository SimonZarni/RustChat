import { useMemo } from 'react'
import { conversationShortcut, searchShortcut } from '../../lib/format'
import type { User } from '../../types'
import { AccountFooter } from '../account/AccountFooter'
import type { useProfile } from '../account/useProfile'
import { CommunitySection } from '../communities/CommunitySection'
import type { useCommunities } from '../communities/useCommunities'
import { ConversationList } from '../conversations/ConversationList'
import type { useConversation } from '../messages/useConversation'
import type { useNotifications } from '../notifications/useNotifications'
import type { useRealtime } from '../realtime/useRealtime'
import type { useVoiceCalls } from '../voice/useVoiceCalls'
import type { Calls } from './useCalls'
import type { ConversationListState } from './useConversationList'
import type { Dialogs } from './useDialogs'

type Props = {
  user: User
  profile: ReturnType<typeof useProfile>['profile']
  list: ConversationListState
  dialogs: Dialogs
  calls: Calls
  voiceCalls: ReturnType<typeof useVoiceCalls>
  communities: ReturnType<typeof useCommunities>
  notifications: ReturnType<typeof useNotifications>
  conversation: ReturnType<typeof useConversation>
  presence: ReturnType<typeof useRealtime>['presence']
  onSignOut: () => void
  onError: (message: string) => void
}

function SidebarHeader({ dialogs, unreadCount }: { dialogs: Dialogs; unreadCount: number }) {
  return <header className="sidebar-header">
    <div><p className="eyebrow">YOUR WORKSPACE</p><h1>Messages</h1></div>
    <div className="sidebar-actions">
      <button className="new-button bell-button" aria-label={unreadCount ? `Notifications, ${unreadCount} unread` : 'Notifications'} title="Notifications" onClick={() => dialogs.setShowNotifications(true)}>
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M6 8a6 6 0 1 1 12 0c0 7 3 8 3 8H3s3-1 3-8" /><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0" /></svg>
        {unreadCount > 0 && <span className="bell-badge" aria-hidden="true">{unreadCount > 99 ? '99+' : unreadCount}</span>}
      </button>
      <button className="new-button" onClick={() => dialogs.setShowNewConversation(true)} aria-label="New conversation" title={`New conversation (${conversationShortcut})`}>+</button>
    </div>
  </header>
}

/** The account rail and the sidebar of channels and conversations. */
export function WorkspaceSidebar({ user, profile, list, dialogs, calls, voiceCalls, communities, notifications, conversation, presence, onSignOut, onError }: Props) {
  const { activeId } = list
  const missedCalls = voiceCalls.calls.filter((call) => call.response === 'missed')
  const notificationNames = useMemo(() => Object.fromEntries(notifications.items.filter((item) => item.actor_id && item.actor_username).reverse().map((item) => [item.actor_id!, item.actor_username!])), [notifications.items])
  const newConversation = () => dialogs.setShowNewConversation(true)

  return <>
    <aside className="workspace-rail" inert={dialogs.showSettings}>
      <div className="rail-brand" aria-label="RustChat">R</div>
      <div className="rail-divider" />
      <div className="rail-avatar" title={user.username}>{user.username.slice(0, 1).toUpperCase()}</div>
      <div className="rail-spacer" />
      <button className="rail-account" onClick={onSignOut} aria-label={`Sign out ${user.username}`} title="Sign out">↗</button>
    </aside>
    <aside className={`conversation-sidebar ${list.mobileList ? 'mobile-visible' : ''}`} inert={dialogs.showSettings}>
      <SidebarHeader dialogs={dialogs} unreadCount={notifications.unreadCount} />
      <button type="button" className="sidebar-search" onClick={() => dialogs.setShowThreads(true)}><span aria-hidden="true">#</span><span>Threads</span></button>
      <button type="button" className="sidebar-search" onClick={() => dialogs.setShowSearch(true)} title={`Search messages (${searchShortcut})`}><span aria-hidden="true">⌕</span><span>Search messages</span><kbd aria-hidden="true">{searchShortcut}</kbd></button>
      <button className="people-entry" onClick={() => dialogs.setShowPeople(true)}><span aria-hidden="true">◎</span> Friends &amp; blocked</button>
      {missedCalls.map((call) => <div className="notification-entry" key={call.id} role="status"><span>Missed call from {call.caller_username}</span><button type="button" onClick={() => void voiceCalls.respond(call, 'dismissed')}>Dismiss</button></div>)}
      <CommunitySection
        state={communities} user={user} activeId={activeId} onOpenConversation={list.openConversation}
        onClearActive={list.clearActive} onChannelDeleted={(id) => list.setActiveId((current) => current === id ? null : current)} onJoinVoice={(channel) => calls.setVoiceTarget({ title: channel.name, channelId: channel.id, tokenPath: `/api/v1/channels/${channel.id}/voice-token` })} onError={onError}
      />
      <div className="section-heading dm-heading">
        <span>DIRECT MESSAGES</span>
        <button onClick={newConversation} aria-label="New direct message">+</button>
      </div>
      <ConversationList
        conversations={list.conversations} activeId={activeId} userId={user.id} profiles={conversation.profiles} notificationNames={notificationNames} presence={presence}
        onSelect={(id) => { list.openConversation(id); onError('') }} onStart={newConversation}
      />
      <AccountFooter ref={dialogs.settingsButtonRef} user={user} profile={profile} onOpenSettings={() => dialogs.setShowSettings(true)} onSignOut={onSignOut} />
    </aside>
  </>
}
