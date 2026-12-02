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

it('filters and pages active timeouts', async () => {
  const item = (name: string) => ({ user_id: name, username: name, expires_at: '2027-01-01T00:00:00Z' })
  const fetchMock = vi.fn(async (url: string) => new Response(JSON.stringify(url.includes('after=next') ? { timeouts: [item('second')] } : { timeouts: [item('first')], next_cursor: 'next' }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><TimeoutsPanel communityId="c1" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.change(screen.getByLabelText('Find timed-out member'), { target: { value: 'first' } })
  fireEvent.change(screen.getByLabelText('Expires within'), { target: { value: '24' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load timeouts' }))
  await screen.findByRole('button', { name: 'Remove timeout for first' })
  expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('search=first&limit=50&within_hours=24'), expect.anything())
  fireEvent.click(screen.getByRole('button', { name: 'Load more timeouts' }))
  await screen.findByRole('button', { name: 'Remove timeout for second' })
  expect(screen.getByRole('button', { name: 'Remove timeout for first' })).toBeInTheDocument()
})

it('reports a load failure and allows retry', async () => {
  const fetchMock = vi.fn().mockRejectedValueOnce(new Error('offline')).mockResolvedValueOnce(new Response(JSON.stringify({ timeouts: [] }), { status: 200 }))
  const onError = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><TimeoutsPanel communityId="c1" onError={onError} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load timeouts' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('offline'))
  fireEvent.click(screen.getByRole('button', { name: 'Load timeouts' }))
  await screen.findByText('No active timeouts.')
})
