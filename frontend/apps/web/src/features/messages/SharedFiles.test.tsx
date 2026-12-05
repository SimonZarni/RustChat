import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { SharedFiles } from './SharedFiles'

afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks() })

it('filters and pages files, shows quota and opens the originating thread message', async () => {
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input)
    const earlier = url.includes('before_sequence=')
    const image = url.includes('category=image')
    return new Response(JSON.stringify({ files: [{ id: earlier ? 'a2' : 'a1', message_id: earlier ? 'm2' : 'm1', message_sequence: earlier ? 2 : 3, thread_root_id: earlier ? 'root' : null, file_name: earlier ? 'earlier.png' : 'recent.png', media_type: 'image/png', byte_size: 1048576, created_at: '2026-01-01T00:00:00Z' }], next_before_sequence: earlier || image ? null : 3, next_before_id: earlier || image ? null : 'a1', used_bytes: 1048576, quota_bytes: 2097152 }))
  })
  vi.stubGlobal('fetch', fetchMock)
  const open = vi.fn(), close = vi.fn()
  render(<SharedFiles conversationId="c1" onClose={close} onOpen={open} />)
  expect(await screen.findByText('Your storage: 1.0 MiB of 2.0 MiB')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Load older files' }))
  fireEvent.click(await screen.findByRole('button', { name: /earlier.png/ }))
  expect(open).toHaveBeenCalledWith({ id: 'm2', conversation_id: 'c1', sequence: 2, thread_root_id: 'root' })
  fireEvent.change(screen.getByLabelText('File type'), { target: { value: 'image' } })
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('category=image'), expect.anything()))
  expect(screen.queryByText('earlier.png')).not.toBeInTheDocument()
  fireEvent.keyDown(window, { key: 'Escape' })
  expect(close).toHaveBeenCalledOnce()
})

it('reports a failed load and retries it', async () => {
  let fail = true
  vi.stubGlobal('fetch', vi.fn(async () => {
    if (fail) return new Response('{}', { status: 500 })
    return new Response(JSON.stringify({ files: [], next_before_sequence: null, next_before_id: null, used_bytes: 0, quota_bytes: null }))
  }))
  render(<SharedFiles conversationId="c1" onClose={vi.fn()} onOpen={vi.fn()} />)
  expect(await screen.findByRole('alert')).toBeInTheDocument()
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(await screen.findByText('No shared files found.')).toBeInTheDocument()
})
