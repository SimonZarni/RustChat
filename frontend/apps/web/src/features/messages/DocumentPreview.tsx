import { useEffect, useState } from 'react'
import { Dialog } from '../../components/Dialog'
import { api, errorMessage } from '../../lib/api'
import type { MessageAttachment } from '../../types'

const MAX_TEXT_BYTES = 256 * 1024
const MAX_PDF_BYTES = 10 * 1024 * 1024

/** Read a bounded response even when an object store omits or misstates Content-Length. */
async function readBounded(response: Response, limit: number): Promise<Uint8Array<ArrayBuffer>> {
  const declared = response.headers.get('content-length')
  if (declared && Number(declared) > limit) throw new Error('File is too large to preview. Download it instead.')
  if (!response.body) throw new Error('This browser cannot stream the preview. Download the file instead.')
  const reader = response.body.getReader()
  const chunks: Uint8Array[] = []
  let size = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.length
      if (size > limit) { await reader.cancel(); throw new Error('File is too large to preview. Download it instead.') }
      chunks.push(value)
    }
  } finally { reader.releaseLock() }
  const bytes = new Uint8Array(size)
  let offset = 0
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.length }
  return bytes
}

function DocumentPreviewDialog({ attachment, onClose }: { attachment: MessageAttachment; onClose: () => void }) {
  const [text, setText] = useState<string | null>(null)
  const [pdf, setPdf] = useState<string | null>(null)
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const isPdf = attachment.media_type === 'application/pdf'
  useEffect(() => {
    const controller = new AbortController()
    let objectUrl: string | null = null
    const limit = isPdf ? MAX_PDF_BYTES : MAX_TEXT_BYTES
    async function load() {
      try {
        if (attachment.byte_size > limit) throw new Error('File is too large to preview. Download it instead.')
        const signed = await api<{ download_url: string }>(`/api/v1/attachments/${attachment.id}/download`, { signal: controller.signal })
        const response = await fetch(signed.download_url, { signal: controller.signal, credentials: 'omit', redirect: 'error', referrerPolicy: 'no-referrer' })
        if (!response.ok) throw new Error(`Storage returned ${response.status}. Try again or download the file.`)
        const bytes = await readBounded(response, limit)
        if (controller.signal.aborted) return
        if (isPdf) {
          if (new TextDecoder().decode(bytes.slice(0, 5)) !== '%PDF-') throw new Error('The file is not a valid PDF. Download it instead.')
          objectUrl = URL.createObjectURL(new Blob([bytes], { type: 'application/pdf' }))
          setPdf(objectUrl)
        } else {
          try { setText(new TextDecoder('utf-8', { fatal: true }).decode(bytes)) }
          catch { throw new Error('The file is not valid UTF-8 text. Download it instead.') }
        }
      } catch (cause) { if (!controller.signal.aborted) setError(`Could not load preview: ${errorMessage(cause, 'Unknown error')}. Check the connection, try again or download the file.`) }
    }
    void load()
    return () => { controller.abort(); if (objectUrl) URL.revokeObjectURL(objectUrl) }
  }, [attachment.id, attachment.byte_size, isPdf, attempt])
  return <Dialog titleId="document-preview-title" closeLabel="Close preview" onClose={onClose} closeOnBackdrop className="document-preview-dialog">
    <h2 id="document-preview-title">{attachment.file_name}</h2>
    {error ? <p role="alert">{error} <button type="button" onClick={() => { setError(''); setAttempt((value) => value + 1) }}>Retry preview</button></p> : !pdf && text === null ? <p role="status">Loading preview...</p> : null}
    {text !== null && <pre className="document-preview-text">{text}</pre>}
    {pdf && <>{navigator.pdfViewerEnabled !== false ? <iframe title={`Preview of ${attachment.file_name}`} src={pdf} referrerPolicy="no-referrer" /> : <p>Your browser does not support an embedded PDF preview.</p>}<p>If your browser cannot display the PDF, <a href={pdf} target="_blank" rel="noopener noreferrer">open it in a new tab</a> or download it.</p></>}
  </Dialog>
}

export function DocumentPreview({ attachment }: { attachment: MessageAttachment }) {
  const [open, setOpen] = useState(false)
  return <><button type="button" onClick={() => setOpen(true)} aria-label={`Preview ${attachment.file_name}`}>Preview</button>{open && <DocumentPreviewDialog attachment={attachment} onClose={() => setOpen(false)} />}</>
}
