import { forwardRef } from 'react'
import { initial } from '../../lib/ids'
import type { User, UserProfile } from '../../types'

type Props = {
  user: User
  profile: UserProfile | null
  onOpenSettings: () => void
  onSignOut: () => void
}

/** Sidebar footer: who is signed in, the entry to the settings page, and sign out. */
export const AccountFooter = forwardRef<HTMLButtonElement, Props>(function AccountFooter({ user, profile, onOpenSettings, onSignOut }, settingsRef) {
  return (
    <footer className="sidebar-profile">
      <div className="profile-avatar">{initial(user.username)}</div>
      <div className="profile-copy"><strong>{profile?.display_name || user.username}</strong><span>@{user.username}</span></div>
      <button ref={settingsRef} type="button" className="new-button settings-button" onClick={onOpenSettings} aria-label="Settings" title="Settings">
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <circle cx="12" cy="12" r="3" />
          <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
        </svg>
      </button>
      <button type="button" className="signout-button" onClick={onSignOut}>Sign out</button>
    </footer>
  )
})
