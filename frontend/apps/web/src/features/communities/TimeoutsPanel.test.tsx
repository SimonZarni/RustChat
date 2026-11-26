import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { MembersSection } from './ManagerSections'
import { TimeoutsPanel } from './TimeoutsPanel'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('applies a timeout for the selected duration', async () => {
  const fetchMock = vi.fn(async () => new Response(null, { status: 204 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => '2', confirm: async () => true }}><MembersSection communityId="c1" ownerId="owner" currentUserId="owner" members={[{ id: 'member', username: 'member', created_at: '2026-01-01T00:00:00Z' }]} setMembers={() => {}} selectedMemberId="" onMemberRemoved={() => {}} onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Timeout member' }))
  await screen.findByText('Timeout applied to member.')
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/timeouts/member', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ duration_seconds: 7200 }) }))
})

it('lists and removes an active timeout', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'DELETE' ? new Response(null, { status: 204 }) : new Response(JSON.stringify({ timeouts: [{ user_id: 'member', username: 'member', expires_at: '2026-12-01T00:00:00Z' }] }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><TimeoutsPanel communityId="c1" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load timeouts' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Remove timeout for member' }))
  await waitFor(() => expect(screen.getByText('No active timeouts.')).toBeInTheDocument())
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/timeouts/member', expect.objectContaining({ method: 'DELETE' }))
})
