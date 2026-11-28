import { useEffect, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { User, UserProfile } from '../../types'

/** Loads the signed-in user's profile once per account; the sidebar and the settings page share it. */
export function useProfile(user: User | null, onError: (message: string) => void) {
  const [state, setState] = useState<{ userId: string; profile: UserProfile } | null>(null)
  const userId = user?.id
  useEffect(() => {
    if (!userId) return
    let alive = true
    api<{ profile: UserProfile }>('/api/v1/auth/profile')
      .then(({ profile }) => { if (alive) setState({ userId, profile }) })
      .catch((cause: unknown) => { if (alive) onError(errorMessage(cause, 'Could not load profile')) })
    return () => { alive = false }
  }, [userId, onError])
  // A profile that belongs to another (or no) account is never shown.
  const profile = state && state.userId === userId ? state.profile : null
  const setProfile = (update: UserProfile | null | ((current: UserProfile | null) => UserProfile | null)) => {
    setState((current) => {
      const previous = current && current.userId === userId ? current.profile : null
      const next = typeof update === 'function' ? update(previous) : update
      return next && userId ? { userId, profile: next } : null
    })
  }
  return { profile, setProfile }
}
