import { useEffect, useRef, useState } from 'react'
import { api } from '../../lib/api'
import type { MessageAttachment } from '../../types'

/** Raster images only. The server independently refuses to sign previews for anything else. */
export const PREVIEWABLE_TYPES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp'])

export const isPreviewable = (attachment: Pick<MessageAttachment, 'media_type'>) => PREVIEWABLE_TYPES.has(attachment.media_type)

/**
 * Inline thumbnail for a verified image attachment. The signed URL is requested only once the
 * placeholder scrolls near the viewport, and the box has a fixed size so loading never shifts the list.
 */
export function AttachmentPreview({ attachment }: { attachment: MessageAttachment }) {
  const box = useRef<HTMLDivElement | null>(null)
  const [visible, setVisible] = useState(typeof IntersectionObserver === 'undefined')
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    const node = box.current
    if (visible || !node) return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setVisible(true)
        observer.disconnect()
      }
    }, { rootMargin: '200px' })
    observer.observe(node)
    return () => observer.disconnect()
  }, [visible])

  useEffect(() => {
    if (!visible) return
    let cancelled = false
    api<{ download_url: string }>(`/api/v1/attachments/${attachment.id}/preview`)
      .then((result) => { if (!cancelled) setUrl(result.download_url) })
      .catch(() => { if (!cancelled) setFailed(true) })
    return () => { cancelled = true }
  }, [visible, attachment.id])

  if (failed) return <span className="attachment-error" role="status">Image preview unavailable. Download the file to view it.</span>
  return (
    <div ref={box} className="attachment-preview" data-loaded={url ? 'true' : 'false'}>
      {url && <img src={url} alt={attachment.file_name} loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setFailed(true)} />}
    </div>
  )
}
