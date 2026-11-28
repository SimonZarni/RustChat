import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { UserProfile } from '../../types'
import { SettingsPage } from './SettingsPage'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const user = { id: 'user-1', username: 'alice', created_at: '2026-11-15T00:00:00Z' }
const profile: UserProfile = { id: 'user-1', username: 'alice', display_name: 'Alice', bio: '', updated_at: '2026-11-15T00:00:00Z' }
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

function setup({ admin = false, ...overrides }: { admin?: boolean; onClose?: () => void; onThemeChange?: (theme: 'light' | 'dark') => void } = {}) {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path === '/api/v1/admin/users') return admin ? json({ users: [{ id: 'user-2', username: 'bobby', created_at: '2026-11-14T00:00:00Z', is_instance_admin: false, deactivated_at: null, suspended_at: null, deleted_at: null }] }) : json({ error: { code: 'INSTANCE_ADMIN_REQUIRED' } }, 403)
    if (path === '/api/v1/notifications/dnd-schedule') return json({ enabled: false, start_time: '22:00', end_time: '07:00', timezone: 'UTC', weekdays: [1, 2, 3, 4, 5, 6, 7] })
    if (path === '/api/v1/conversations/dm/notification-preferences') return json({ conversation_id: 'dm', messages_enabled: true, mentions_enabled: true, muted: false, muted_until: null })
    if (path === '/api/v1/auth/sessions') return json({ sessions: [{ id: 's1', created_at: '2026-11-15T00:00:00Z', expires_at: '2026-12-15T00:00:00Z', current: true }] })
    if (path === '/api/v1/auth/privacy') return json({ privacy: { discoverable: true, profile_visibility: 'everyone', presence_visible: true } })
    return json({})
  })
  vi.stubGlobal('fetch', fetchMock)
  const onClose = overrides.onClose ?? vi.fn()
  render(<SettingsPage
    user={user} profile={profile} onProfileChange={vi.fn()} theme="light" onThemeChange={overrides.onThemeChange ?? vi.fn()} onUserChange={vi.fn()} onAccountClosed={vi.fn()}
    notificationTargets={[{ id: 'dm', label: 'chattwo' }]} notificationCommunities={[]} onClose={onClose} onError={vi.fn()}
  />)
  return { fetchMock, onClose }
}

describe('SettingsPage', () => {
  it('lists every account section and shows the profile first', async () => {
    setup()
    const nav = screen.getByRole('navigation', { name: 'Settings sections' })
    for (const name of ['Profile', 'Appearance', 'Notifications', 'Privacy', 'Security', 'Email', 'Two-step verification', 'Account']) {
      expect(within(nav).getByRole('button', { name: new RegExp(`^${name}`) })).toBeInTheDocument()
    }
    expect(screen.getByRole('heading', { level: 2, name: 'Profile' })).toBeInTheDocument()
    expect(screen.getByLabelText('Display name')).toHaveValue('Alice')
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'Settings' })).toHaveFocus())
  })

  it('switches sections and marks the current one', () => {
    const onThemeChange = vi.fn()
    setup({ onThemeChange })
    const nav = screen.getByRole('navigation', { name: 'Settings sections' })
    fireEvent.click(within(nav).getByRole('button', { name: /^Appearance/ }))
    expect(screen.getByRole('heading', { level: 2, name: 'Appearance' })).toBeInTheDocument()
    expect(within(nav).getByRole('button', { name: /^Appearance/ })).toHaveAttribute('aria-current', 'page')
    expect(within(nav).getByRole('button', { name: /^Profile/ })).not.toHaveAttribute('aria-current')
    fireEvent.change(screen.getByLabelText('Theme'), { target: { value: 'dark' } })
    expect(onThemeChange).toHaveBeenCalledWith('dark')
  })

  it('holds the notification settings that used to be a separate dialog', async () => {
    const { fetchMock } = setup()
    fireEvent.click(screen.getByRole('button', { name: /^Notifications/ }))
    expect(screen.getByRole('heading', { level: 2, name: 'Notifications' })).toBeInTheDocument()
    expect(await screen.findByText('Do not disturb')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Save quiet hours' })).toBeInTheDocument()
    await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/conversations/dm/notification-preferences', expect.anything()))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('loads a section only when it is opened', async () => {
    const { fetchMock } = setup()
    expect(fetchMock).not.toHaveBeenCalledWith('/api/v1/auth/sessions', expect.anything())
    fireEvent.click(screen.getByRole('button', { name: /^Security/ }))
    expect(await screen.findByText('This session')).toBeInTheDocument()
    expect(fetchMock).toHaveBeenCalledWith('/api/v1/auth/sessions', expect.anything())
    fireEvent.click(screen.getByRole('button', { name: /^Privacy/ }))
    expect(await screen.findByLabelText('Who can view my profile')).toBeInTheDocument()
  })

  it('offers instance administration only to administrators', async () => {
    setup()
    await waitFor(() => expect(screen.getAllByRole('button', { name: /^Account/ })).toHaveLength(1))
    expect(screen.queryByRole('button', { name: /^Instance administration/ })).not.toBeInTheDocument()
    cleanup()
    setup({ admin: true })
    fireEvent.click(await screen.findByRole('button', { name: /^Instance administration/ }))
    expect(await screen.findByText(/bobby · Active/)).toBeInTheDocument()
  })

  it('closes with the button and with Escape, but not while a dialog has focus', () => {
    const onClose = vi.fn()
    setup({ onClose })
    fireEvent.click(screen.getByRole('button', { name: 'Close settings' }))
    expect(onClose).toHaveBeenCalledTimes(1)
    fireEvent.keyDown(document, { key: 'Escape' })
    expect(onClose).toHaveBeenCalledTimes(2)
    const dialog = document.createElement('div')
    dialog.setAttribute('role', 'dialog')
    document.body.append(dialog)
    fireEvent.keyDown(document, { key: 'Escape' })
    expect(onClose).toHaveBeenCalledTimes(2)
    dialog.remove()
  })

  it('has a way back to the section list for narrow screens', () => {
    setup()
    const page = screen.getByRole('region', { name: 'Settings' })
    expect(page).toHaveAttribute('data-view', 'nav')
    fireEvent.click(within(page).getByRole('button', { name: /^Security/ }))
    expect(page).toHaveAttribute('data-view', 'content')
    fireEvent.click(within(page).getByRole('button', { name: /All settings/ }))
    expect(page).toHaveAttribute('data-view', 'nav')
  })
})
