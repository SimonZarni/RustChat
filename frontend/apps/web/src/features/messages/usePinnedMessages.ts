import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { api, ApiRequestError, errorMessage } from '../../lib/api'
import type { Message } from '../../types'

const EMPTY_MESSAGES: Message[] = []

/** The server is authoritative; events are hints and reconnect always reloads. */
export function usePinnedMessages(conversationId: string | undefined) {
  const [state, setState] = useState<{ conversationId: string; messages: Message[]; error: string } | null>(null)
  const messages = state && state.conversationId === conversationId ? state.messages : EMPTY_MESSAGES
  const error = state && state.conversationId === conversationId ? state.error : ''
  const generation = useRef(0)
  const active = useRef(conversationId)
  useLayoutEffect(() => { active.current = conversationId }, [conversationId])

  const reload = useCallback(async () => {
    const id = conversationId
    if (!id) return
    const request = ++generation.current
    try {
      const result = await api<{ messages: Message[] }>(`/api/v1/conversations/${id}/pins`)
      if (request === generation.current && active.current === id) setState({ conversationId: id, messages: Array.isArray(result.messages) ? result.messages : [], error: '' })
    } catch (cause) {
      if (request === generation.current && active.current === id) setState({ conversationId: id, messages: [], error: errorMessage(cause, 'Could not load pinned messages') })
    }
  }, [conversationId])

  useEffect(() => {
    void Promise.resolve().then(reload)
    const update = (event: Event) => { if ((event as CustomEvent<string>).detail === conversationId) void reload() }
    const reconnect = () => { void reload() }
    window.addEventListener('rustchat:pins-updated', update)
    window.addEventListener('rustchat:pins-reconnected', reconnect)
    // Repair a missed ephemeral hint even if the socket itself stayed open.
    const timer = window.setInterval(() => { void reload() }, 30_000)
    const requests = generation
    return () => { requests.current++; window.clearInterval(timer); window.removeEventListener('rustchat:pins-updated', update); window.removeEventListener('rustchat:pins-reconnected', reconnect) }
  }, [conversationId, reload])

  const toggle = useCallback(async (message: Message) => {
    if (!conversationId || message.conversation_id !== conversationId) return
    const pinned = messages.some((item) => item.id === message.id)
    generation.current++
    try {
      await api(`/api/v1/conversations/${conversationId}/messages/${message.id}/pin`, { method: pinned ? 'DELETE' : 'PUT' })
      await reload()
    } catch (cause) {
      if (active.current === conversationId) {
        generation.current++
        setState({ conversationId, messages, error: cause instanceof ApiRequestError && cause.status === 404 ? 'Could not update this pin. The message may be unavailable or you may need permission to manage messages.' : errorMessage(cause, 'Could not update pinned message') })
      }
    }
  }, [conversationId, messages, reload])

  return { messages, ids: new Set(messages.map((message) => message.id)), error, reload, toggle }
}
