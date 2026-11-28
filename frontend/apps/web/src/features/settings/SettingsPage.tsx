import { useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from 'react'
import { api } from '../../lib/api'
import type { Theme } from '../../lib/useTheme'
import type { InstanceUser, User, UserProfile } from '../../types'
import { AccountActionsSection } from '../account/AccountActionsSection'
import { AppearanceSection } from '../account/AppearanceSection'
import { EmailSection } from '../account/EmailSection'
import { InstanceAdminSection } from '../account/InstanceAdminSection'
import { MfaSection } from '../account/MfaSection'
import { PrivacySection } from '../account/PrivacySection'
import { ProfileSection } from '../account/ProfileSection'
import { SecuritySection } from '../account/SecuritySection'
import { NotificationPreferencesPanel } from '../notifications/NotificationPreferencesPanel'

export type SettingsSectionId = 'profile' | 'appearance' | 'notifications' | 'privacy' | 'security' | 'email' | 'mfa' | 'account' | 'admin'

type Props = {
  user: User
  profile: UserProfile | null
  onProfileChange: Dispatch<SetStateAction<UserProfile | null>>
  theme: Theme
  onThemeChange: (theme: Theme) => void
  onUserChange: (user: User) => void
  onAccountClosed: (notice: string) => void
  notificationTargets: { id: string; label: string }[]
  notificationCommunities: { id: string; name: string }[]
  onClose: () => void
  onError: (message: string) => void
  initialSection?: SettingsSectionId
}

const SECTIONS: { id: SettingsSectionId; label: string; description: string }[] = [
  { id: 'profile', label: 'Profile', description: 'Username, display name and bio' },
  { id: 'appearance', label: 'Appearance', description: 'Light or dark theme' },
  { id: 'notifications', label: 'Notifications', description: 'Quiet hours, alerts and muting' },
  { id: 'privacy', label: 'Privacy', description: 'Discoverability, profile and presence' },
  { id: 'security', label: 'Security', description: 'Password and active sessions' },
  { id: 'email', label: 'Email', description: 'Recovery address' },
  { id: 'mfa', label: 'Two-step verification', description: 'Authenticator app and recovery codes' },
  { id: 'account', label: 'Account', description: 'Deactivate or delete your account' },
  { id: 'admin', label: 'Instance administration', description: 'Manage accounts on this server' },
]

/**
 * Full-page settings. Phones show the list of sections first and then one
 * section at a time; wider screens show both side by side. It is rendered over
 * the workspace, which stays mounted underneath so nothing in progress is lost.
 */
export function SettingsPage({ user, profile, onProfileChange, theme, onThemeChange, onUserChange, onAccountClosed, notificationTargets, notificationCommunities, onClose, onError, initialSection }: Props) {
  const [section, setSection] = useState<SettingsSectionId>(initialSection ?? 'profile')
  // Only matters on phones: which of the two panes is showing.
  const [view, setView] = useState<'nav' | 'content'>(initialSection ? 'content' : 'nav')
  const [adminUsers, setAdminUsers] = useState<InstanceUser[] | null>(null)
  // Bumped when the user picks a section; the effect below moves focus once that section has rendered.
  const [focusRequest, setFocusRequest] = useState(0)
  const titleRef = useRef<HTMLHeadingElement | null>(null)
  const contentTitleRef = useRef<HTMLHeadingElement | null>(null)
  const onCloseRef = useRef(onClose)
  useEffect(() => { onCloseRef.current = onClose })

  useEffect(() => { titleRef.current?.focus() }, [])
  useEffect(() => { if (focusRequest > 0) contentTitleRef.current?.focus() }, [focusRequest])
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      // A dialog opened from here handles its own Escape first.
      if (document.querySelector('[role="dialog"]')) return
      onCloseRef.current()
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [])
  // The admin API answers 403 to everyone else, so its answer decides whether the section is offered.
  useEffect(() => {
    let alive = true
    api<{ users: InstanceUser[] }>('/api/v1/admin/users')
      .then(({ users }) => { if (alive) setAdminUsers(Array.isArray(users) ? users : null) })
      .catch(() => { if (alive) setAdminUsers(null) })
    return () => { alive = false }
  }, [])

  const sections = useMemo(() => SECTIONS.filter((item) => item.id !== 'admin' || adminUsers !== null), [adminUsers])
  const current = sections.find((item) => item.id === section) ?? sections[0]!

  function choose(id: SettingsSectionId) {
    setSection(id)
    setView('content')
    // Move reading position to the new section's heading for keyboard and screen reader users.
    setFocusRequest((count) => count + 1)
  }

  return (
    <section className="settings-page" aria-labelledby="settings-title" data-view={view}>
      <header className="settings-header">
        <h1 id="settings-title" tabIndex={-1} ref={titleRef}>Settings</h1>
        <button type="button" className="settings-close" onClick={onClose} aria-label="Close settings">
          <span aria-hidden="true">✕</span><span className="settings-close-label">Close</span>
        </button>
      </header>
      <div className="settings-body">
        <nav className="settings-nav" aria-label="Settings sections">
          <ul>
            {sections.map((item) => (
              <li key={item.id}>
                <button type="button" className={item.id === current.id ? 'selected' : ''} aria-current={item.id === current.id ? 'page' : undefined} onClick={() => choose(item.id)}>
                  <strong>{item.label}</strong>
                  <small>{item.description}</small>
                </button>
              </li>
            ))}
          </ul>
        </nav>
        <div className="settings-content">
          <button type="button" className="settings-back" onClick={() => setView('nav')}><span aria-hidden="true">←</span> All settings</button>
          <h2 tabIndex={-1} ref={contentTitleRef}>{current.label}</h2>
          <p className="muted settings-lead">{current.description}</p>
          {current.id === 'profile' && (profile
            ? <ProfileSection user={user} profile={profile} onProfileChange={onProfileChange} onUserChange={onUserChange} onError={onError} />
            : <p className="muted">Loading profile…</p>)}
          {current.id === 'appearance' && <AppearanceSection theme={theme} onThemeChange={onThemeChange} />}
          {current.id === 'notifications' && <NotificationPreferencesPanel targets={notificationTargets} communities={notificationCommunities} userId={user.id} onError={onError} />}
          {current.id === 'privacy' && <PrivacySection onError={onError} />}
          {current.id === 'security' && <SecuritySection onError={onError} />}
          {current.id === 'email' && <EmailSection onError={onError} />}
          {current.id === 'mfa' && <MfaSection onError={onError} />}
          {current.id === 'account' && <AccountActionsSection onError={onError} onAccountClosed={onAccountClosed} />}
          {current.id === 'admin' && adminUsers && <InstanceAdminSection users={adminUsers} onUsersChange={setAdminUsers} onError={onError} />}
        </div>
      </div>
    </section>
  )
}
