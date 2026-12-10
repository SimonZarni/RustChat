import { useCallback, useRef, useState } from 'react'
import { api, errorMessage } from '../../../lib/api'
import type { Message, MessageReaction } from '../../../types'

/** Reactions on the loaded messages, from pages, realtime events and this user. */
export function useReactions(activeId: string | null, onError: (message: string) => void) {
  const [reactions, setReactions] = useState<Record<string, MessageReaction[]>>({})
  const [pendingReactions, setPendingReactions] = useState<Record<string, boolean>>({})
  const seenReactionEventIds = useRef(new Set<string>())

  const replaceReactionsForMessages = useCallback((messageIds: string[], incoming: MessageReaction[]) => {
    setReactions((current) => {
      const next = { ...current }
      for (const id of messageIds) delete next[id]
      for (const reaction of incoming) next[reaction.message_id] = [...(next[reaction.message_id] ?? []), reaction]
      return next
    })
  }, [])

  const updateReactionCount = useCallback((messageId: string, emoji: string, added: boolean) => {
    setReactions((current) => {
      const messageReactions = [...(current[messageId] ?? [])]
      const index = messageReactions.findIndex((reaction) => reaction.emoji === emoji)
      if (index < 0 && added) {
        messageReactions.push({ message_id: messageId, emoji, count: 1, reacted_by_me: false })
      } else if (index >= 0) {
        const existing = messageReactions[index]!
        const count = existing.count + (added ? 1 : -1)
        if (count <= 0) messageReactions.splice(index, 1)
        else messageReactions[index] = { ...existing, count }
      }
      return { ...current, [messageId]: messageReactions }
    })
  }, [])

  /** Applies a reaction event once, ignoring replays of the same event id. */
  const applyReactionEvent = useCallback((eventId: string, messageId: string, emoji: string, added: boolean) => {
    const seen = seenReactionEventIds.current
    if (seen.has(eventId)) return
    seen.add(eventId)
    if (seen.size > 1024) seen.delete(seen.values().next().value!)
    updateReactionCount(messageId, emoji, added)
  }, [updateReactionCount])

  const toggleReaction = useCallback(async (message: Message, emoji: string) => {
    const key = `${message.id}:${emoji}`
    if (pendingReactions[key] || !activeId) return
    const existing = reactions[message.id]?.find((reaction) => reaction.emoji === emoji)
    const method = existing?.reacted_by_me ? 'DELETE' : 'PUT'
    setPendingReactions((current) => ({ ...current, [key]: true }))
    try {
      const result = await api<{ reactions: MessageReaction[] }>(`/api/v1/conversations/${activeId}/messages/${message.id}/reactions`, { method, body: JSON.stringify({ emoji }) })
      replaceReactionsForMessages([message.id], result.reactions)
    } catch (cause) {
      onError(errorMessage(cause, 'Could not update reaction'))
    } finally {
      setPendingReactions((current) => { const next = { ...current }; delete next[key]; return next })
    }
  }, [activeId, pendingReactions, reactions, replaceReactionsForMessages, onError])

  const resetReactions = useCallback(() => {
    setReactions({})
    setPendingReactions({})
    seenReactionEventIds.current.clear()
  }, [])

  return { reactions, setReactions, pendingReactions, toggleReaction, replaceReactionsForMessages, applyReactionEvent, resetReactions }
}
