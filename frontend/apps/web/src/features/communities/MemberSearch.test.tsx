import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { MembersSection } from './ManagerSections'
import type { CommunityRole } from '../../types'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })
const date = '2026-01-01T00:00:00Z'
const role = { id: 'r1', community_id: 'c1', name: 'Helpers', position: 1, permissions: 0, is_default: false } as CommunityRole
const member = (id: string) => ({ id, username: id, created_at: date, timed_out: id === 'ben' })
function renderPanel() {
  return render(<DialogsContext.Provider value={{ prompt: async () => null, confirm: async () => true }}><MembersSection communityId="c1" ownerId="owner" currentUserId="owner" members={[]} setMembers={vi.fn()} selectedMemberId="" onMemberRemoved={vi.fn()} onError={vi.fn()} searchable roles={[role]} /></DialogsContext.Provider>)
}

it('searches on the server, filters roles and timeouts, and loads later pages', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input)
    const more = url.includes('after_username=')
    const filtered = url.includes('q=ben')
    return new Response(JSON.stringify({ members: filtered ? [member('ben')] : more ? [member('older')] : [member('alice')], next_cursor: filtered || more ? null : { username: 'alice', id: 'a' }, can_manage_members: true }))
  })
  vi.stubGlobal('fetch', fetchMock)
  renderPanel()
  expect(await screen.findByText('alice')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Load more members' }))
  expect(await screen.findByText('older')).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('Find member'), { target: { value: 'ben' } })
  fireEvent.change(screen.getByLabelText('Role'), { target: { value: 'r1' } })
  fireEvent.change(screen.getByLabelText('Member status'), { target: { value: 'timed_out' } })
  fireEvent.click(screen.getByRole('button', { name: 'Apply member filters' }))
  expect(await screen.findByText('ben · timed out')).toBeInTheDocument()
  expect(screen.queryByText('older')).not.toBeInTheDocument()
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('status=timed_out&q=ben&role_id=r1'), expect.anything()))
})

it('reports a failed member search and lets the user retry', async () => {
  let fail = true
  vi.stubGlobal('fetch', vi.fn(async () => fail ? new Response('{}', { status: 500 }) : new Response(JSON.stringify({ members: [], next_cursor: null, can_manage_members: true }))))
  renderPanel()
  expect(await screen.findByRole('alert')).toBeInTheDocument()
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('No members match these filters.')).toBeInTheDocument()
})

it('refreshes after removal and ignores an older page still in flight', async () => {
  let finishOlder: ((response: Response) => void) | undefined
  let removed = false
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    if (init?.method === 'DELETE') { removed = true; return new Response(null, { status: 204 }) }
    if (url.includes('after_username=')) return new Promise<Response>((resolve) => { finishOlder = resolve })
    return new Response(JSON.stringify({ members: [member(removed ? 'bob' : 'alice')], next_cursor: removed ? null : { username: 'alice', id: 'a' }, can_manage_members: true }))
  }))
  renderPanel()
  expect(await screen.findByText('alice')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Load more members' }))
  fireEvent.click(screen.getByRole('button', { name: 'Remove' }))
  expect(await screen.findByText('bob')).toBeInTheDocument()
  finishOlder?.(new Response(JSON.stringify({ members: [member('alice')], next_cursor: null, can_manage_members: true })))
  await waitFor(() => expect(screen.queryByText('alice')).not.toBeInTheDocument())
})
