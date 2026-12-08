import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { ModerationHistory } from './ModerationHistory'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status })
const note = { id: 'n1', author_username: 'mod', body: 'Warned about links', created_at: '2026-01-01T00:00:00Z', can_delete: true }

function show(currentUserId = 'me', onError = vi.fn(), confirm = vi.fn(async () => true)) {
  render(<DialogsContext.Provider value={{ confirm } as never}><ModerationHistory communityId="c1" currentUserId={currentUserId} onError={onError} /></DialogsContext.Provider>)
  return { onError, confirm }
}

async function selectAlice() {
  fireEvent.click(screen.getByRole('button', { name: 'Search members' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Select alice (former member)' }))
}

const search = { members: [{ id: 'u1', username: 'alice', status: 'former' }], next_cursor: null }

it('finds a former member, then filters and pages their history', async () => {
  const fetchMock = vi.fn(async (url: string) => {
    if (url.includes('/moderation/members')) return json(search)
    if (url.endsWith('/notes')) return json({ notes: [], next_cursor: null })
    return json(url.includes('before=')
      ? { entries: [{ id: '2', event_type: 'member.banned', created_at: '2026-01-01T00:00:00Z', details: {}, actor_username: 'mod' }], next_cursor: null }
      : { entries: [{ id: '1', event_type: 'spam.message_blocked', created_at: '2026-01-02T00:00:00Z', details: { reason: 'repeated messages', count: 3 } }], next_cursor: 'cursor' })
  })
  vi.stubGlobal('fetch', fetchMock)
  show()
  await selectAlice()
  fireEvent.change(screen.getByLabelText('Event type'), { target: { value: 'bans' } })
  fireEvent.change(screen.getByLabelText('From date'), { target: { value: '2026-01-01' } })
  fireEvent.change(screen.getByLabelText('To date'), { target: { value: '2026-01-31' } })
  fireEvent.click(screen.getByRole('button', { name: 'Load history' }))
  await screen.findByText(/repeated messages/)
  fireEvent.click(screen.getByRole('button', { name: 'Load more history' }))
  await screen.findByText('Member banned')
  expect(screen.getByText('by mod')).toBeTruthy()
  const last = new URL(fetchMock.mock.calls.at(-1)![0], 'http://test')
  expect(last.pathname).toBe('/api/v1/communities/c1/members/u1/moderation-history')
  expect(last.searchParams.get('category')).toBe('bans')
  expect(last.searchParams.get('since')).toBe(new Date('2026-01-01T00:00:00').toISOString())
  expect(last.searchParams.get('until')).toBe(new Date('2026-02-01T00:00:00').toISOString())
  expect(last.searchParams.get('before')).toBe('cursor')

  fireEvent.change(screen.getByLabelText('From date'), { target: { value: '2026-03-01' } })
  expect(screen.getByRole('alert').textContent).toContain('from date is after')
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Load history' }).disabled).toBe(true)
  expect(screen.queryByText('Member banned')).toBeNull()
})

it('adds a note, reusing its ID after a failed attempt, and deletes after confirmation', async () => {
  let saved = false
  let attempts = 0
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (url.includes('/moderation/members')) return json(search)
    if (init?.method === 'PUT') {
      if (++attempts === 1) return json({ error: { message: 'Network trouble' } }, 500)
      saved = true
      return new Response(null, { status: 204 })
    }
    if (init?.method === 'DELETE') return new Response(null, { status: 204 })
    return json({ notes: saved ? [note] : [], next_cursor: null })
  })
  vi.stubGlobal('fetch', fetchMock)
  const { onError, confirm } = show()
  await selectAlice()
  await screen.findByText('No notes yet.')
  fireEvent.change(screen.getByLabelText('New note'), { target: { value: '  Warned about links ' } })
  fireEvent.click(screen.getByRole('button', { name: 'Add note' }))
  await waitFor(() => expect(onError).toHaveBeenCalledWith('Network trouble'))
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Add note' }).disabled).toBe(false))
  fireEvent.click(screen.getByRole('button', { name: 'Add note' }))
  await screen.findByRole('button', { name: 'Delete note' })
  expect(screen.getByText('Warned about links', { selector: 'p' })).toBeTruthy()
  const writes = fetchMock.mock.calls.filter(([, init]) => init?.method === 'PUT')
  expect(writes).toHaveLength(2)
  expect(writes[0]![0]).toBe(writes[1]![0])
  expect(writes[1]![1]?.body).toBe(JSON.stringify({ body: 'Warned about links' }))

  fireEvent.click(screen.getByRole('button', { name: 'Delete note' }))
  await screen.findByText('No notes yet.')
  expect(confirm).toHaveBeenCalled()
})

it('does not request notes about yourself', async () => {
  const fetchMock = vi.fn(async (_url: string) => json(search))
  vi.stubGlobal('fetch', fetchMock)
  show('u1')
  await selectAlice()
  expect(screen.queryByLabelText('New note')).toBeNull()
  expect(fetchMock).toHaveBeenCalledTimes(1)
})

it('summarizes repeat problems, drops results for another period, and opens a record', async () => {
  const row = { id: 'u2', username: 'bobby', status: 'banned', open_reports: 1, resolved_reports: 2, reporters: 1, blocked_attempts: 8, timeouts: 1, bans: 1, removals: 0, last_event_at: '2026-01-05T00:00:00Z' }
  const fetchMock = vi.fn(async (url: string) => {
    if (url.includes('/repeat-offenders')) {
      if (url.includes('before=')) return json({ members: [{ ...row, id: 'u3', username: 'carol', status: 'member' }], minimum_events: 3, next_cursor: null })
      return json({ members: url.includes('days=7') ? [] : [row], minimum_events: 3, next_cursor: url.includes('days=7') ? null : 'next' })
    }
    return json({ notes: [], next_cursor: null })
  })
  vi.stubGlobal('fetch', fetchMock)
  show()
  fireEvent.click(screen.getByRole('button', { name: 'Show repeat problems' }))
  await screen.findByText('3 reports (1 open) from 1 person · 8 blocked messages · 1 timeout · 1 ban')
  fireEvent.click(screen.getByRole('button', { name: 'More members with repeat problems' }))
  await screen.findByRole('button', { name: 'Review carol' })
  expect(fetchMock.mock.calls.at(-1)![0]).toBe('/api/v1/communities/c1/moderation/repeat-offenders?days=30&before=next')

  fireEvent.click(screen.getByRole('button', { name: 'Review bobby (banned)' }))
  await screen.findByText('No notes yet.')
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Record for bobby' }))

  fireEvent.change(screen.getByLabelText('Period'), { target: { value: '7' } })
  expect(screen.queryByRole('button', { name: 'Review carol' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Show repeat problems' }))
  await screen.findByText('No members with repeat problems in this period.')
})
