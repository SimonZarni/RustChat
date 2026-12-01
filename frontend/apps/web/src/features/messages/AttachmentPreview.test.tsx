import { cleanup, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { MessageAttachment } from '../../types'
import { AttachmentPreview, isPreviewable } from './AttachmentPreview'

const attachment = (media_type: string): MessageAttachment => ({
  id: 'attachment-1', message_id: 'message-1', file_name: 'cat.png', media_type, byte_size: 10, created_at: '',
})

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

describe('isPreviewable', () => {
  it('allows only raster image types', () => {
    for (const type of ['image/png', 'image/jpeg', 'image/gif', 'image/webp']) expect(isPreviewable(attachment(type))).toBe(true)
    for (const type of ['image/svg+xml', 'application/pdf', 'text/plain', 'text/html']) expect(isPreviewable(attachment(type))).toBe(false)
  })
})

describe('AttachmentPreview', () => {
  it('requests a signed preview URL and renders the image with its file name as alt text', async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ download_url: 'https://objects.test/signed' }), { status: 200 }))
    vi.stubGlobal('fetch', fetchMock)
    render(<AttachmentPreview attachment={attachment('image/png')} />)
    const image = await screen.findByRole('img', { name: 'cat.png' })
    expect(image).toHaveAttribute('src', 'https://objects.test/signed')
    expect(image).toHaveAttribute('referrerpolicy', 'no-referrer')
    expect(fetchMock.mock.calls[0]?.[0]).toBe('/api/v1/attachments/attachment-1/preview')
  })

  it('explains when the server refuses the preview', async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ error: { code: 'UNSUPPORTED_ATTACHMENT_TYPE' } }), { status: 415 }))
    vi.stubGlobal('fetch', fetchMock)
    render(<AttachmentPreview attachment={attachment('image/png')} />)
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Image preview unavailable'))
    expect(screen.queryByRole('img')).toBeNull()
  })
})
