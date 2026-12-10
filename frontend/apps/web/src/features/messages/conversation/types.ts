import type { MutableRefObject } from 'react'
import type { Message, MessageReaction } from '../../../types'

/** The ID of the open conversation, readable after an await to spot a switch. */
export type ActiveIdRef = MutableRefObject<string | null>

/** One page of history, as the messages endpoint returns it. */
export type MessagePage = { messages: Message[]; next_before: number | null; thread_unread?: Record<string, number> }

export type ReplaceReactions = (messageIds: string[], incoming: MessageReaction[]) => void
