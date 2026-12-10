import { lazy, Suspense, useMemo } from 'react'
import { errorMessage } from '../../lib/api'
import type { Theme } from '../../lib/useTheme'
import type { User } from '../../types'
import type { useProfile } from '../account/useProfile'
import type { useCommunities } from '../communities/useCommunities'
import { NewConversationDialog } from '../conversations/NewConversationDialog'
import type { useConversation } from '../messages/useConversation'
import { ThreadsInbox } from '../messages/ThreadsInbox'
import { NotificationDialog } from '../notifications/NotificationDialog'
import type { useNotifications } from '../notifications/useNotifications'
import { SearchDialog } from '../search/SearchDialog'
import { SettingsPage } from '../settings/SettingsPage'
import { PeopleDialog } from '../social/PeopleDialog'
import { IncomingCallDialog } from '../voice/IncomingCallDialog'
import type { useVoiceCalls } from '../voice/useVoiceCalls'
import type { Calls } from './useCalls'
import type { ConversationListState } from './useConversationList'
import type { Dialogs } from './useDialogs'
import type { MessageJump } from './useMessageJump'
import type { OpenNotified } from './useOpenNotified'

const VoiceRoomDialog = lazy(() => import('../voice/VoiceRoomDialog').then((module) => ({ default: module.VoiceRoomDialog })))

type Props = {
  user: User
  userProfile: ReturnType<typeof useProfile>
  list: ConversationListState
  dialogs: Dialogs
  calls: Calls
  jump: MessageJump
  communities: ReturnType<typeof useCommunities>
  notifications: ReturnType<typeof useNotifications>
  voiceCalls: ReturnType<typeof useVoiceCalls>
  conversation: ReturnType<typeof useConversation>
  openNotified: OpenNotified
  theme: Theme
  onThemeChange: (theme: Theme) => void
  onUserChange: (user: User) => void
  onAccountClosed: (notice: string) => void
  onError: (message: string) => void
}

/** Conversations as pickers show them, with direct ones named after the other person. */
function useNotificationTargets({ list, user, conversation }: Props) {
  return useMemo(() => list.conversations.map((item) => ({ id: item.id, label: item.kind === 'direct' ? item.members.filter((memberId) => memberId !== user.id).map((memberId) => conversation.profiles[memberId]?.username).find(Boolean) ?? 'Direct message' : item.name ?? 'Group conversation' })), [list.conversations, user.id, conversation.profiles])
}

function NavigationDialogs(props: Props) {
  const { list, dialogs, jump, openNotified, onError } = props
  const targets = useNotificationTargets(props)
  return <>
    {dialogs.showNewConversation && (
      <NewConversationDialog
        onClose={() => dialogs.setShowNewConversation(false)} onError={onError}
        onCreated={(created) => { list.setConversations((current) => [created, ...current.filter((item) => item.id !== created.id)]); list.openConversation(created.id) }}
      />
    )}
    {dialogs.showThreads && <ThreadsInbox onClose={() => dialogs.setShowThreads(false)} onOpen={(item) => { dialogs.setShowThreads(false); jump.setOpenThread({ conversation: item.conversation_id, root: item.root_id }); void openNotified(item.conversation_id, item.community_id) }} />}
    {dialogs.showSearch && <SearchDialog conversations={targets} activeThreadRoot={jump.openThread?.conversation === list.activeId ? jump.openThread.root : undefined} onClose={() => dialogs.setShowSearch(false)} onOpen={(hit) => { dialogs.setShowSearch(false); jump.openSearchHit(hit) }} />}
    {dialogs.showPeople && <PeopleDialog onClose={() => dialogs.setShowPeople(false)} onError={onError} />}
  </>
}

function Notifications({ list, dialogs, jump, communities, notifications, openNotified, onError }: Props) {
  async function attempt(action: Promise<unknown>, failure: string) {
    try { await action } catch (cause) { onError(errorMessage(cause, failure)) }
  }
  if (!dialogs.showNotifications) return null
  return <NotificationDialog
    items={notifications.items} unreadCount={notifications.unreadCount} onClose={() => dialogs.setShowNotifications(false)}
    onRead={(id) => attempt(notifications.markRead(id), 'Could not update notification')}
    onReadAll={() => attempt(notifications.markAllRead(), 'Could not update notifications')}
    onRefresh={notifications.refresh}
    onOpenConversation={(id, _kind, communityId, threadRoot) => { jump.setOpenThread(threadRoot ? { conversation: id, root: threadRoot } : null); void openNotified(id, communityId) }} onOpenFriends={() => dialogs.setShowPeople(true)}
    onOpenCommunity={(id) => { communities.setSelectedCommunityId(id); list.showList() }}
  />
}

function Settings(props: Props) {
  const { user, userProfile, dialogs, communities, theme, onThemeChange, onUserChange, onAccountClosed, onError } = props
  const targets = useNotificationTargets(props)
  const communityOptions = useMemo(() => communities.communities.map(({ id, name }) => ({ id, name })), [communities.communities])
  if (!dialogs.showSettings) return null
  return <SettingsPage
    user={user} profile={userProfile.profile} onProfileChange={userProfile.setProfile} theme={theme} onThemeChange={onThemeChange} onUserChange={onUserChange} onAccountClosed={onAccountClosed}
    notificationTargets={targets} notificationCommunities={communityOptions}
    onClose={() => dialogs.setShowSettings(false)} onError={onError}
  />
}

function CallDialogs({ calls, voiceCalls, onError }: Props) {
  const { voiceTarget, startingCall } = calls
  const incomingCall = !voiceTarget && !startingCall ? voiceCalls.calls.find((call) => call.response === 'pending') : undefined
  const busyCalls = voiceTarget ? voiceCalls.calls.filter((call) => call.response === 'pending') : []
  return <>
    {incomingCall && <IncomingCallDialog key={incomingCall.id} call={incomingCall} onExpire={() => void voiceCalls.refresh()} onAccept={() => calls.accept(incomingCall)} onDecline={async () => { await voiceCalls.respond(incomingCall, 'declined') }} />}
    {voiceTarget && <Suspense fallback={null}><VoiceRoomDialog target={voiceTarget} onClose={calls.closeVoice} onError={onError} incomingCalls={busyCalls} onDeclineCall={(call) => void voiceCalls.respond(call, 'declined')} /></Suspense>}
  </>
}

/** Everything that opens over the workspace. */
export function WorkspaceDialogs(props: Props) {
  return <>
    <NavigationDialogs {...props} />
    <Notifications {...props} />
    <Settings {...props} />
    <CallDialogs {...props} />
  </>
}
