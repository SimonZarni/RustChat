import { useEffect, useState } from 'react'
import { api } from '../../lib/api'
import { readVerifyEmailToken } from '../../lib/links'
import type { User } from '../../types'

/** Who is signed in, and what to show before that is known. */
export function useSession() {
  const [user, setUser] = useState<User | null>(null)
  const [checkingSession, setCheckingSession] = useState(true)
  const [signedOutNotice, setSignedOutNotice] = useState('')
  const [verifyEmailToken, setVerifyEmailToken] = useState(readVerifyEmailToken)

  useEffect(() => {
    let alive = true
    api<{ user: User }>('/api/v1/auth/me')
      .then(({ user: current }) => { if (alive) setUser(current) })
      .catch(() => {})
      .finally(() => { if (alive) setCheckingSession(false) })
    return () => { alive = false }
  }, [])

  return { user, setUser, checkingSession, signedOutNotice, setSignedOutNotice, verifyEmailToken, setVerifyEmailToken }
}

export type Session = ReturnType<typeof useSession>
