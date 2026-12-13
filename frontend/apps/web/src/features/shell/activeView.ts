import { displayName } from '../../lib/format'
import type { Channel, Community, Conversation, User } from '../../types'

type Params = {
  activeId: string | null
  userId: string
  conversations: Conversation[]
  channels: Channel[]
  communities: Community[]
  selectedCommunityId: string | null
  profiles: Record<string, User | undefined>
}

/** Describes the open conversation or channel for the chat panel's header and composer. */
export function activeView({ activeId, userId, conversations, channels, communities, selectedCommunityId, profiles }: Params) {
  const conversation = conversations.find((item) => item.id === activeId)
  const channel = channels.find((item) => item.conversation_id === activeId)
  if (!activeId || !(conversation || channel)) return null

  const community = communities.find((item) => item.id === selectedCommunityId)
  const channelCount = channels.filter((item) => item.community_id === selectedCommunityId).length
  const forumChannelId = channel?.channel_type === 'forum' ? channel.id : undefined
  const directPeerName = conversation?.kind === 'direct'
    ? conversation.members.filter((memberId) => memberId !== userId).map((memberId) => profiles[memberId]?.username).find(Boolean)
    : undefined
  const title = channel?.name ?? (conversation ? directPeerName ?? displayName(conversation, userId) : 'Your messages')
  return {
    id: activeId,
    title,
    subtitle: conversation?.kind === 'group'
      ? `${conversation.members.length} members`
      : channel ? `${channelCount} channels · ${community?.name ?? 'Community'}` : 'Private conversation',
    avatar: forumChannelId ? '☰' : channel ? '#' : conversation?.kind === 'group' ? 'G' : 'D',
    placeholder: channel ? `Message #${channel.name}` : `Message ${title}`,
    readOnly: channel?.read_only ?? false,
    voiceCapable: Boolean(conversation && !channel),
    communityId: channel?.community_id,
    forumChannelId,
    threadCapable: channel ? channel.channel_type !== 'voice' : Boolean(conversation),
  }
}
