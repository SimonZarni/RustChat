import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { ReportMemberDialog, ReportsPanel } from './Reports'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('submits a member report with a reason', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'POST'
    ? new Response('{}', { status: 201 })
    : new Response(JSON.stringify({ members: [{ id: 'me', username: 'me' }, { id: 'other', username: 'other' }], next_cursor: null }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  const close = vi.fn()
  render(<ReportMemberDialog communityId="community" userId="me" onClose={close} onError={() => {}} />)
  fireEvent.click(screen.getByRole('button', { name: 'Search members' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Select other' }))
  fireEvent.change(screen.getByLabelText('Reason'), { target: { value: 'Spam' } })
  fireEvent.click(screen.getByRole('button', { name: 'Submit report' }))
  await waitFor(() => expect(close).toHaveBeenCalled())
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/community/reports', expect.objectContaining({ method: 'POST', body: JSON.stringify({ target_user_id: 'other', reason: 'Spam' }) }))
})

it('loads and resolves reports with a resolution', async () => {
  let open = true
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'POST') { open = false; return new Response(null, { status: 204 }) }
    return new Response(JSON.stringify({ reports: open ? [{ id: 'r1', target_kind: 'message', target_message_id: 'm1', channel_name: 'chat', message_content: 'edited', evidence_content: 'hello', reason: 'Spam', reporter_id: 'u1', created_at: '2026-01-01T00:00:00Z' }] : [] }), { status: 200 })
  }))
  const prompt = vi.fn(async () => 'Reviewed')
  render(<DialogsContext.Provider value={{ prompt, confirm: async () => true }}><ReportsPanel communityId="community" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load reports' }))
  await screen.findByText('hello')
  expect(screen.getByText('Message when reported:')).toBeInTheDocument()
  expect(screen.queryByText('edited')).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Resolve report' }))
  await screen.findByText('No open reports.')
  expect(prompt).toHaveBeenCalled()
})

it('paginates, filters and resolves selected reports', async () => {
  const report = (id: string) => ({ id, target_kind: 'user', target_user_id: 'user', reason: `Reason ${id}`, created_at: '2026-01-01T00:00:00Z' })
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    if (init?.method === 'POST') return new Response(null, { status: 204 })
    if (url.includes('status=resolved')) return new Response(JSON.stringify({ reports: [] }), { status: 200 })
    if (url.includes('after=next')) return new Response(JSON.stringify({ reports: [report('r2')] }), { status: 200 })
    return new Response(JSON.stringify({ reports: [report('r1')], next_cursor: 'next' }), { status: 200 })
  })
  vi.stubGlobal('fetch', fetchMock)
  render(<DialogsContext.Provider value={{ prompt: async () => 'Reviewed', confirm: async () => true }}><ReportsPanel communityId="community" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load reports' }))
  await screen.findByText('Reason r1')
  fireEvent.click(screen.getByRole('button', { name: 'Load more reports' }))
  await screen.findByText('Reason r2')
  fireEvent.click(screen.getByRole('checkbox', { name: 'Select report r1' }))
  fireEvent.click(screen.getByRole('checkbox', { name: 'Select report r2' }))
  fireEvent.click(screen.getByRole('button', { name: 'Resolve selected (2)' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/community/reports/bulk-resolve', expect.objectContaining({ method: 'POST', body: JSON.stringify({ report_ids: ['r1', 'r2'], resolution: 'Reviewed' }) })))
  await screen.findByRole('button', { name: 'Refresh reports' })
  fireEvent.change(screen.getByLabelText('Report status'), { target: { value: 'resolved' } })
  await screen.findByText('No reports found.')
})
