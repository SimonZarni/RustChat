import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { MessageAttachment } from '../../types'
import { DocumentPreview } from './DocumentPreview'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })
const attachment = (media_type: string, byte_size = 12): MessageAttachment => ({ id: 'a', message_id: 'm', file_name: media_type === 'application/pdf' ? 'report.pdf' : 'notes.txt', media_type, byte_size, created_at: '' })
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status })

it('renders text as text rather than executing HTML', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : new Response('<img src=x onerror=alert(1)>', { status: 200 })))
  render(<DocumentPreview attachment={attachment('text/plain')} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview notes.txt' }))
  expect(await screen.findByText('<img src=x onerror=alert(1)>')).toBeInTheDocument()
  expect(screen.queryByRole('img')).not.toBeInTheDocument()
})

it('creates a PDF preview from validated bytes and revokes it on close', async () => {
  const create = vi.fn(() => 'blob:test-pdf')
  const revoke = vi.fn()
  vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL: create, revokeObjectURL: revoke }))
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : new Response('%PDF-1.7 test', { status: 200 })))
  render(<DocumentPreview attachment={attachment('application/pdf')} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview report.pdf' }))
  expect(await screen.findByTitle('Preview of report.pdf')).toHaveAttribute('src', 'blob:test-pdf')
  expect(create).toHaveBeenCalledOnce()
  fireEvent.click(screen.getByRole('button', { name: 'Close preview' }))
  expect(revoke).toHaveBeenCalledWith('blob:test-pdf')
})

it('reports failed storage requests and permits retry', async () => {
  let fail = true
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : fail ? new Response('', { status: 403 }) : new Response('ready', { status: 200 })))
  render(<DocumentPreview attachment={attachment('text/plain')} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview notes.txt' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('403')
  fail = false
  fireEvent.click(screen.getByRole('button', { name: 'Retry preview' }))
  expect(await screen.findByText('ready')).toBeInTheDocument()
})

it('rejects oversized previews and invalid PDF signatures', async () => {
  const fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  const view = render(<DocumentPreview attachment={attachment('application/pdf', 11 * 1024 * 1024)} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview report.pdf' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('too large')
  expect(fetchMock).not.toHaveBeenCalled()
  view.unmount()
  fetchMock.mockImplementation(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : new Response('<html>not a PDF</html>', { status: 200 }))
  render(<DocumentPreview attachment={attachment('application/pdf')} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview report.pdf' }))
  await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('not a valid PDF'))
})


it('enforces the byte limit even when metadata says the file is small', async () => {
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : new Response(new Uint8Array(256 * 1024 + 1), { status: 200 })))
  render(<DocumentPreview attachment={attachment('text/plain', 1)} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview notes.txt' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('too large')
})

it('offers a fallback when the browser has no PDF viewer', async () => {
  vi.stubGlobal('navigator', { pdfViewerEnabled: false })
  vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL: () => 'blob:test-pdf', revokeObjectURL: vi.fn() }))
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => String(input).startsWith('/api/') ? json({ download_url: 'https://storage.test/file' }) : new Response('%PDF-1.7', { status: 200 })))
  render(<DocumentPreview attachment={attachment('application/pdf')} />)
  fireEvent.click(screen.getByRole('button', { name: 'Preview report.pdf' }))
  expect(await screen.findByText('Your browser does not support an embedded PDF preview.')).toBeInTheDocument()
  expect(screen.getByRole('link', { name: 'open it in a new tab' })).toHaveAttribute('href', 'blob:test-pdf')
})
