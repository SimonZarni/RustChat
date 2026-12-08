import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { EscalationSettingsPanel } from './EscalationSettingsPanel'
import { EscalationSuggestions } from './EscalationSuggestions'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status })
const member = (id: string, username: string) => ({ id, username, block_records: 3, blocked_attempts: 12, last_blocked_at: '2026-01-01T00:00:00Z' })

function show(confirm = vi.fn(async () => true)) {
  const onError = vi.fn()
  const onSelect = vi.fn()
  render(<DialogsContext.Provider value={{ confirm } as never}><EscalationSuggestions communityId="c1" onError={onError} onSelect={onSelect} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Check for suggestions' }))
  return { onError, onSelect, confirm }
}

it('says when suggestions are off', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => json({ enabled: false, window_hours: 24, timeout_minutes: 60, members: [] })))
  show()
  await screen.findByText(/Suggestions are off/)
})

it('applies nothing without confirmation, then applies or dismisses on request', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method ? new Response(null, { status: 204 }) : json({ enabled: true, window_hours: 24, timeout_minutes: 60, members: [member('u1', 'alice'), member('u2', 'bobby')] }))
  vi.stubGlobal('fetch', fetchMock)
  const confirm = vi.fn(async () => false)
  const { onSelect } = show(confirm)
  const apply = await screen.findByRole('button', { name: 'Time out alice for 1 hour' })
  fireEvent.click(apply)
  await waitFor(() => expect(confirm).toHaveBeenCalled())
  expect(fetchMock).toHaveBeenCalledTimes(1)

  fireEvent.click(screen.getByRole('button', { name: 'View record of alice' }))
  expect(onSelect).toHaveBeenCalledWith({ id: 'u1', username: 'alice', status: 'member' })

  confirm.mockResolvedValue(true)
  fireEvent.click(apply)
  await screen.findByText('alice was timed out.')
  expect(fetchMock).toHaveBeenLastCalledWith('/api/v1/communities/c1/timeouts/u1', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ duration_seconds: 3600 }) }))

  fireEvent.click(screen.getByRole('button', { name: 'Dismiss suggestion for bobby' }))
  await screen.findByText('Suggestion for bobby dismissed.')
  expect(fetchMock).toHaveBeenLastCalledWith('/api/v1/communities/c1/moderation/suggestions/u2/dismiss', expect.objectContaining({ method: 'POST' }))
  expect(screen.getByText('No suggestions right now.')).toBeTruthy()
})

it('keeps a suggestion when applying it fails', async () => {
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => init?.method ? json({ error: { message: 'Not allowed' } }, 404) : json({ enabled: true, window_hours: 24, timeout_minutes: 2880, members: [member('u1', 'alice')] })))
  const { onError } = show()
  fireEvent.click(await screen.findByRole('button', { name: 'Time out alice for 2 days' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('Not allowed'))
  expect(screen.getByRole('button', { name: 'Time out alice for 2 days' })).toBeTruthy()
})

it('loads the default settings off and saves an opt-in', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method ? new Response(null, { status: 204 }) : json({ enabled: false, block_threshold: 3, window_hours: 24, timeout_minutes: 60 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<EscalationSettingsPanel communityId="c1" onError={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Configure suggestions' }))
  const box = await screen.findByRole<HTMLInputElement>('checkbox', { name: 'Suggest timeouts to moderators' })
  expect(box.checked).toBe(false)
  fireEvent.click(box)
  fireEvent.click(screen.getByRole('button', { name: 'Save suggestion settings' }))
  await screen.findByText('Timeout suggestion settings saved.')
  expect(fetchMock).toHaveBeenLastCalledWith('/api/v1/communities/c1/escalation-settings', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ enabled: true, block_threshold: 3, window_hours: 24, timeout_minutes: 60 }) }))
})
