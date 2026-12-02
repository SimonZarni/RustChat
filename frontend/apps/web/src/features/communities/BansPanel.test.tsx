import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { BansPanel } from './BansPanel'
import { MembersSection } from './ManagerSections'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('bans a member for the selected duration', async () => {
  const fetchMock = vi.fn(async () => new Response(null, { status: 204 }))
  vi.stubGlobal('fetch', fetchMock)
  const setMembers = vi.fn()
  render(<DialogsContext.Provider value={{ prompt: async () => '24', confirm: async () => true }}><MembersSection communityId="c1" ownerId="owner" currentUserId="owner" members={[{ id: 'member', username: 'member', created_at: '2026-01-01T00:00:00Z' }]} setMembers={setMembers} selectedMemberId="" onMemberRemoved={() => {}} onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Ban member' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/bans/member', expect.objectContaining({ method: 'POST', body: JSON.stringify({ duration_seconds: 86400 }) })))
  expect(setMembers).toHaveBeenCalled()
})

it('lists and unbans members', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'DELETE' ? new Response(null, { status: 204 }) : new Response(JSON.stringify({ bans: [{ user_id: 'member', username: 'member', created_at: '2026-01-01T00:00:00Z', expires_at: null }] }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><BansPanel communityId="c1" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load bans' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Unban member' }))
  await screen.findByText('No active bans.')
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/bans/member', expect.objectContaining({ method: 'DELETE' }))
})

it('filters and pages the active ban list', async () => {
  const ban = (name: string) => ({ user_id: name, username: name, created_at: '2026-01-01T00:00:00Z', expires_at: null })
  const fetchMock = vi.fn(async (url: string) => new Response(JSON.stringify(url.includes('after=next') ? { bans: [ban('second')] } : { bans: [ban('first')], next_cursor: 'next' }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><BansPanel communityId="c1" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.change(screen.getByLabelText('Ban type'), { target: { value: 'permanent' } })
  fireEvent.change(screen.getByLabelText('Find banned member'), { target: { value: 'first' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load bans' }))
  await screen.findByRole('button', { name: 'Unban first' })
  expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('kind=permanent&search=first'), expect.anything())
  fireEvent.click(screen.getByRole('button', { name: 'Load more bans' }))
  await screen.findByRole('button', { name: 'Unban second' })
  expect(screen.getByRole('button', { name: 'Unban first' })).toBeInTheDocument()
})
