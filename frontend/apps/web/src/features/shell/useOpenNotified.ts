import { useCallback } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { Category, Channel, Conversation } from '../../types'
import type { useCommunities } from '../communities/useCommunities'
import type { ConversationListState } from './useConversationList'

/** Opens a conversation or channel known only by ID, loading what it needs first. */
export function useOpenNotified(list: ConversationListState, communities: ReturnType<typeof useCommunities>, onError: (message: string) => void) {
  const { conversationRequestRef, navigationRequestRef, setConversations, openConversation } = list
  const { setSelectedCommunityId, setChannels, setCategories } = communities

  return useCallback(async (conversationId: string, communityId: string | null) => {
    const request = ++navigationRequestRef.current
    // Discard any older list request so it cannot overwrite the newly loaded conversation.
    conversationRequestRef.current += 1
    try {
      if (communityId) {
        const [channels, categories] = await Promise.all([
          api<{ channels: Channel[] }>(`/api/v1/communities/${communityId}/channels`),
          api<{ categories: Category[] }>(`/api/v1/communities/${communityId}/categories`),
        ])
        if (request !== navigationRequestRef.current) return false
        if (!channels.channels.some((channel) => channel.conversation_id === conversationId)) throw new Error('This channel is no longer available.')
        setSelectedCommunityId(communityId)
        setChannels(channels.channels)
        setCategories(categories.categories)
        onError('')
        openConversation(conversationId)
        return true
      }
      const result = await api<{ conversation: Conversation }>(`/api/v1/conversations/${conversationId}`)
      if (request !== navigationRequestRef.current) return false
      conversationRequestRef.current += 1
      setConversations((current) => [result.conversation, ...current.filter((item) => item.id !== result.conversation.id)])
      onError('')
      openConversation(conversationId)
      return true
    } catch (cause) {
      if (request === navigationRequestRef.current) onError(errorMessage(cause, 'Could not open conversation'))
      return false
    }
  }, [setSelectedCommunityId, setChannels, setCategories, openConversation, onError, conversationRequestRef, navigationRequestRef, setConversations])
}

export type OpenNotified = ReturnType<typeof useOpenNotified>
