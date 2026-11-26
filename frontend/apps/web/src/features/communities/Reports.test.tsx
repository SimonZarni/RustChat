import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { ReportMemberDialog, ReportsPanel } from './Reports'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

it('submits a member report with a reason', async () => {
  const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => init?.method === 'POST'
    ? new Response('{}', { status: 201 })
    : new Response(JSON.stringify({ members: [{ id: 'me', username: 'me' }, { id: 'other', username: 'other' }] }), { status: 200 }))
  vi.stubGlobal('fetch', fetchMock)
  const close = vi.fn()
  render(<ReportMemberDialog communityId="community" userId="me" onClose={close} onError={() => {}} />)
  await screen.findByRole('option', { name: 'other' })
  fireEvent.change(screen.getByLabelText('Member'), { target: { value: 'other' } })
  fireEvent.change(screen.getByLabelText('Reason'), { target: { value: 'Spam' } })
  fireEvent.click(screen.getByRole('button', { name: 'Submit report' }))
  await waitFor(() => expect(close).toHaveBeenCalled())
  expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/community/reports', expect.objectContaining({ method: 'POST', body: JSON.stringify({ target_user_id: 'other', reason: 'Spam' }) }))
})

it('loads and resolves reports with a resolution', async () => {
  let open = true
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'POST') { open = false; return new Response(null, { status: 204 }) }
    return new Response(JSON.stringify({ reports: open ? [{ id: 'r1', target_kind: 'message', target_message_id: 'm1', channel_name: 'chat', message_content: 'hello', reason: 'Spam', reporter_id: 'u1', created_at: '2026-01-01T00:00:00Z' }] : [] }), { status: 200 })
  }))
  const prompt = vi.fn(async () => 'Reviewed')
  render(<DialogsContext.Provider value={{ prompt, confirm: async () => true }}><ReportsPanel communityId="community" onError={() => {}} /></DialogsContext.Provider>)
  fireEvent.click(screen.getByRole('button', { name: 'Load reports' }))
  await screen.findByText('hello')
  fireEvent.click(screen.getByRole('button', { name: 'Resolve report' }))
  await screen.findByText('No open reports.')
  expect(prompt).toHaveBeenCalled()
})
