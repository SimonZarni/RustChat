import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { NotificationPreferencesPanel } from './NotificationPreferencesPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear() })
const onError = vi.fn()
const targets: { id: string; label: string }[] = []
const communities: { id: string; name: string }[] = []
const dnd = { enabled: false, start_time: '22:00', end_time: '08:00', timezone: 'UTC', weekdays: [1] }

it('explains the different scope of community events and conversation alerts', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const path = String(input)
    const body = path.endsWith('/channels') ? { channels: [] } : path.includes('/communities/') ? { community_id: 'g', member_events_enabled: true, channel_events_enabled: true } : path.includes('/conversations/') ? { conversation_id: 'c', messages_enabled: true, mentions_enabled: true, muted: false, muted_until: null } : dnd
    return new Response(JSON.stringify(body))
  }))
  render(<NotificationPreferencesPanel targets={[{ id: 'c', label: 'Chat' }]} communities={[{ id: 'g', name: 'Group' }]} userId="me" onError={onError} />)
  expect(screen.getByText(/membership and channel changes in the selected community/)).toBeInTheDocument()
  expect(screen.getByText(/do not inherit the community-event settings/)).toBeInTheDocument()
  expect(await screen.findByRole('checkbox', { name: 'New messages' })).toBeChecked()
})

it('explains when server push is not configured', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => new Response(JSON.stringify(String(input).endsWith('push-config') ? { enabled: false, public_key: null } : dnd), { status: 200 })))
  render(<NotificationPreferencesPanel targets={targets} communities={communities} userId="me" onError={onError} />)
  fireEvent.click(screen.getByRole('button', { name: 'Enable background alerts' }))
  expect(await screen.findByRole('status')).toHaveTextContent('not configured on this server')
})

it('detects a missing browser subscription rather than claiming background alerts work', async () => {
  localStorage.setItem('rustchat.pushSubscriptionId:me', 'old-id')
  vi.stubGlobal('Notification', class { static permission = 'granted' })
  vi.stubGlobal('PushManager', class {})
  vi.stubGlobal('navigator', { serviceWorker: { getRegistration: vi.fn(async () => ({ pushManager: { getSubscription: async () => null } })) } })
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => new Response(JSON.stringify(String(input).endsWith('push-config') ? { enabled: true, public_key: 'key' } : dnd), { status: 200 })))
  render(<NotificationPreferencesPanel targets={targets} communities={communities} userId="me" onError={onError} />)
  expect(await screen.findByRole('status')).toHaveTextContent('subscription is missing')
  expect(screen.getByRole('button', { name: 'Enable background alerts' })).toBeEnabled()
})

it('removes an expired server registration without unsubscribing another account', async () => {
  localStorage.setItem('rustchat.pushSubscriptionId:me', 'old-id')
  localStorage.setItem('rustchat.pushSubscriptionId:other', 'other-id')
  const unsubscribe = vi.fn(async () => true)
  vi.stubGlobal('Notification', class { static permission = 'granted' })
  vi.stubGlobal('PushManager', class {})
  vi.stubGlobal('navigator', { serviceWorker: { getRegistration: vi.fn(async () => ({ pushManager: { getSubscription: async () => ({ unsubscribe }) } })) } })
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => init?.method === 'DELETE' ? new Response(JSON.stringify({ error: { code: 'NOT_FOUND' } }), { status: 404 }) : new Response(JSON.stringify(String(input).endsWith('push-config') ? { enabled: false, public_key: null } : dnd), { status: 200 })))
  render(<NotificationPreferencesPanel targets={targets} communities={communities} userId="me" onError={onError} />)
  await screen.findByText(/not configured on this server/)
  fireEvent.click(screen.getByRole('button', { name: 'Remove saved background setup' }))
  expect(await screen.findByText('Background alerts are off for this account.')).toBeInTheDocument()
  expect(localStorage.getItem('rustchat.pushSubscriptionId:me')).toBeNull()
  expect(unsubscribe).not.toHaveBeenCalled()
})
