import { useCallback, useEffect, useState } from 'react'
import { api, errorMessage } from '../../lib/api'

export type BlockedMember = { user_id: string; username: string }
type Restrictions = { can_moderate: boolean; members: BlockedMember[] }

const NOTHING: Restrictions = { can_moderate: false, members: [] }

/**
 * Who has video turned off in a community voice channel, and the means to change it.
 * `roster` changes when people come and go, which is when the list is read again.
 */
export function useVideoModeration(channelId: string | undefined, roster: string, setError: (message: string) => void) {
  const [restrictions, setRestrictions] = useState<Restrictions>(NOTHING)
  const [changes, setChanges] = useState(0)
  const base = channelId ? `/api/v1/channels/${channelId}/video-restrictions` : null

  useEffect(() => {
    if (!base || !roster) return
    let alive = true
    // Without the list there are simply no moderator controls; the call still works.
    void api<Restrictions>(base).then((found) => { if (alive) setRestrictions(found) }).catch(() => {})
    return () => { alive = false }
  }, [base, roster, changes])

  const change = useCallback(async (userId: string, method: 'PUT' | 'DELETE') => {
    if (!base) return
    try {
      await api(`${base}/${userId}`, { method })
      setError('')
    } catch (cause) { setError(errorMessage(cause, 'Could not change video for this member')) }
    // The block is stored even when the voice server is unreachable, so always reread.
    setChanges((count) => count + 1)
  }, [base, setError])

  return {
    canModerate: restrictions.can_moderate,
    blocked: restrictions.members,
    block: useCallback((userId: string) => change(userId, 'PUT'), [change]),
    allow: useCallback((userId: string) => change(userId, 'DELETE'), [change]),
  }
}
