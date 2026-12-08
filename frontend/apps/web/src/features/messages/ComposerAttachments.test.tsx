import { act, cleanup, createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MessageComposer } from './MessageComposer'

class FakeXhr {
  static puts: string[] = []
  upload: { onprogress: null } = { onprogress: null }
  status = 200
  onload: (() => void) | null = null
  onerror: (() => void) | null = null
  onabort: (() => void) | null = null
  open(_method: string, url: string) { FakeXhr.puts.push(url) }
  setRequestHeader() {}
  send() { queueMicrotask(() => this.onload?.()) }
  abort() { this.onabort?.() }
}

let reservations: { file_name: string; content_type: string }[] = []

beforeEach(() => {
  localStorage.clear()
  reservations = []
  FakeXhr.puts = []
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input)
    if (path.endsWith('/attachments') && init?.method === 'POST') {
      reservations.push(JSON.parse(String(init.body)))
      return new Response(JSON.stringify({ attachment_id: `att-${reservations.length}`, upload_url: `https://objects.test/${reservations.length}`, required_content_type: 'application/octet-stream' }), { status: 200 })
    }
    return new Response(JSON.stringify({}), { status: 200 })
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

function setup(readOnly = false) {
  render(<MessageComposer userId="me" conversationId="dm-1" placeholder="Message" readOnly={readOnly} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onSend={vi.fn().mockResolvedValue(undefined)} onTyping={vi.fn()} />)
  return screen.getByLabelText('Write a message') as HTMLTextAreaElement
}
const file = (name: string, type: string) => new File(['content'], name, { type })

const EVENT_NAMES = { dragenter: 'dragEnter', dragover: 'dragOver', dragleave: 'dragLeave', drop: 'drop', paste: 'paste' } as const

/** A drag or paste event carrying the given data, as a browser would build it. Page-level events are fired on the body and bubble to the window. */
function dataEvent(kind: keyof typeof EVENT_NAMES, target: Element | Window, data: { files?: File[]; types?: string[]; text?: string }) {
  const transfer = { files: data.files ?? [], types: data.types ?? (data.files?.length ? ['Files'] : ['text/plain']), dropEffect: 'none', getData: () => data.text ?? '' }
  const node = target instanceof Element ? target : document.body
  const event = kind === 'paste' ? createEvent.paste(node, { clipboardData: transfer }) : createEvent[EVENT_NAMES[kind]](node, { dataTransfer: transfer })
  act(() => { fireEvent(node, event) })
  return event
}

describe('pasting files', () => {
  it('attaches a pasted screenshot instead of pasting anything into the text', async () => {
    const box = setup()
    const event = dataEvent('paste', box, { files: [file('image.png', 'image/png')] })
    expect(event.defaultPrevented).toBe(true)
    await waitFor(() => expect(reservations).toEqual([{ file_name: 'image.png', content_type: 'image/png', byte_size: 7, draft: true }]))
    expect(await screen.findByText(/Ready/)).toBeInTheDocument()
    expect(box.value).toBe('')
  })

  it('leaves the paste alone when the clipboard also holds text', () => {
    const box = setup()
    const event = dataEvent('paste', box, { files: [file('range.png', 'image/png')], text: 'a1\tb1' })
    expect(event.defaultPrevented).toBe(false)
    expect(reservations).toEqual([])
  })

  it('declines file types that cannot be attached and says why', async () => {
    const box = setup()
    dataEvent('paste', box, { files: [file('archive.zip', 'application/zip')] })
    expect(await screen.findByText(/One file was not attached: only images, PDFs and text files/)).toBeInTheDocument()
    expect(reservations).toEqual([])
  })

  it('does nothing in a read-only conversation', () => {
    const box = setup(true)
    const event = dataEvent('paste', box, { files: [file('image.png', 'image/png')] })
    expect(event.defaultPrevented).toBe(false)
    expect(reservations).toEqual([])
  })
})

describe('dropping files', () => {
  it('shows a drop target while files are dragged over the page and attaches what is dropped', async () => {
    setup()
    expect(screen.queryByText('Drop files to attach')).not.toBeInTheDocument()
    dataEvent('dragenter', window, { types: ['Files'] })
    expect(screen.getByText('Drop files to attach')).toBeInTheDocument()
    const over = dataEvent('dragover', window, { types: ['Files'] })
    expect(over.defaultPrevented).toBe(true)
    const drop = dataEvent('drop', window, { files: [file('notes.txt', 'text/plain'), file('photo.jpg', 'image/jpeg')] })
    expect(drop.defaultPrevented).toBe(true)
    expect(screen.queryByText('Drop files to attach')).not.toBeInTheDocument()
    await waitFor(() => expect(reservations.map((item) => item.file_name)).toEqual(['notes.txt', 'photo.jpg']))
  })

  it('hides the drop target when the drag leaves the page', () => {
    setup()
    dataEvent('dragenter', window, { types: ['Files'] })
    dataEvent('dragleave', window, { types: ['Files'] })
    expect(screen.queryByText('Drop files to attach')).not.toBeInTheDocument()
  })

  it('ignores dragged text and links', () => {
    setup()
    const enter = dataEvent('dragenter', window, { types: ['text/plain'] })
    expect(enter.defaultPrevented).toBe(false)
    expect(screen.queryByText('Drop files to attach')).not.toBeInTheDocument()
    expect(dataEvent('drop', window, { types: ['text/uri-list'] }).defaultPrevented).toBe(false)
  })

  it('attaches at most ten files and says so', async () => {
    setup()
    const many = Array.from({ length: 12 }, (_, index) => file(`pic-${index}.png`, 'image/png'))
    dataEvent('drop', window, { files: many })
    await waitFor(() => expect(reservations).toHaveLength(10))
    expect(screen.getByText(/You can attach up to 10 files to one message/)).toBeInTheDocument()
  })

  it('still stops the browser opening the file when the conversation is read-only, but attaches nothing', () => {
    setup(true)
    expect(dataEvent('dragenter', window, { types: ['Files'] }).defaultPrevented).toBe(true)
    expect(screen.queryByText('Drop files to attach')).not.toBeInTheDocument()
    expect(dataEvent('drop', window, { files: [file('image.png', 'image/png')] }).defaultPrevented).toBe(true)
    expect(reservations).toEqual([])
  })

  it('stops listening once the composer is gone', () => {
    setup()
    cleanup()
    expect(dataEvent('dragenter', window, { types: ['Files'] }).defaultPrevented).toBe(false)
  })
})


it('explains upload reservation failures and offers a recovery action', async () => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ error: { message: 'Storage unavailable' } }), { status: 503 })))
  const box = setup()
  dataEvent('paste', box, { files: [file('photo.png', 'image/png')] })
  expect(await screen.findByRole('alert')).toHaveTextContent('Problem starting the upload: Storage unavailable')
  expect(screen.getByRole('alert')).toHaveTextContent('Remove the file and try again')
  expect(screen.getByRole('button', { name: 'Send message' })).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'Remove photo.png' }))
  expect(screen.queryByRole('alert')).not.toBeInTheDocument()
})


it('cleans up a reservation that arrives after the user removes the file', async () => {
  let completeReservation: ((response: Response) => void) | undefined
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'POST' && String(input).endsWith('/attachments')) return await new Promise<Response>((resolve) => { completeReservation = resolve })
    return new Response(null, { status: 204 })
  })
  vi.stubGlobal('fetch', fetchMock)
  const box = setup()
  dataEvent('paste', box, { files: [file('photo.png', 'image/png')] })
  await waitFor(() => expect(completeReservation).toBeDefined())
  fireEvent.click(screen.getByRole('button', { name: 'Remove photo.png' }))
  await act(async () => { completeReservation?.(new Response(JSON.stringify({ attachment_id: 'late', upload_url: 'https://objects.test/file', required_content_type: 'application/octet-stream' }), { status: 200 })) })
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/v1/attachments/late', expect.objectContaining({ method: 'DELETE' })))
  expect(FakeXhr.puts).toEqual([])
})
