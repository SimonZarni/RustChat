import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent } from 'react'
import { createPortal } from 'react-dom'
import { api, errorMessage } from '../../lib/api'
import { initial } from '../../lib/ids'
import type { Message, User } from '../../types'
import { EmojiPicker } from './EmojiPicker'
import { findMentionQuery, insertMention, rankMembers } from './mentions'
import { useSyncedDraft } from './useSyncedDraft'
import { useDraftAttachments, type Upload } from './useDraftAttachments'

/** File types the server accepts as attachments; anything else is declined up front with an explanation. */
const ATTACHABLE_TYPES = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'application/pdf', 'text/plain'])
const MAX_ATTACHMENTS = 10

type Props = {
  userId: string
  conversationId: string
  threadRootId?: string
  sendContext?: string
  placeholder: string
  readOnly: boolean
  replyTo: Message | null
  replyAuthor: string
  /** People who can be @mentioned in this conversation (not the signed-in user). */
  members?: User[]
  onCancelReply: () => void
  /** Rejects when the message could not be sent, so the draft is restored. */
  onSend: (content: string, attachmentIds: string[], draftClear?: { userId: string; revision?: number; content?: string; replyToId?: string | null }, clientMessageId?: string) => Promise<void>
  onTyping: (active: boolean) => void
}

/** Per-conversation composer. Mount it with a `key` per conversation so each keeps its own unsent draft. */
// eslint-disable-next-line max-lines-per-function -- predates the limit
export function MessageComposer({ userId, conversationId, threadRootId, sendContext, placeholder, readOnly, replyTo, replyAuthor, members = [], onCancelReply, onSend, onTyping }: Props) {
  const synced = useSyncedDraft(userId, conversationId, threadRootId)
  const { draft, update: setDraft } = synced
  const { current: draftRecord, updateReply } = synced
  const previousReply = useRef<string | null>(null)
  useEffect(() => {
    const current = replyTo?.id ?? null
    const previous = previousReply.current
    previousReply.current = current
    if (current && current !== previous) updateReply(current)
    else if (!current && previous && draftRecord.current.reply_to_message_id === previous) updateReply(null)
  }, [replyTo?.id, updateReply, draftRecord])
  const [sending, setSending] = useState(false)
  const sendingRef = useRef(false)
  const [uploads, setUploads] = useState<Upload[]>([])
  const xhrs = useRef(new Map<string, XMLHttpRequest>())
  const dismissed = useRef(new Set<string>())
  const refreshStored = useDraftAttachments(conversationId, threadRootId, uploads, setUploads, sendingRef, dismissed)
  // Reservations that have not finished; finished files stay on the server with the draft.
  const attachmentIds = useRef(new Map<string, string>())
  const activeUploads = useRef(new Set<string>())
  const typingCallback = useRef(onTyping)
  typingCallback.current = onTyping

  // @mention suggestions for the name being typed at the caret.
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const listId = useId()
  const [caret, setCaret] = useState(0)
  const [dismissedAt, setDismissedAt] = useState<number | null>(null)
  const [activeIndex, setActiveIndex] = useState(0)
  const pendingCaret = useRef<number | null>(null)
  const pendingFocus = useRef(false)
  const [attachNotice, setAttachNotice] = useState('')
  const [draggingFiles, setDraggingFiles] = useState(false)
  const mention = findMentionQuery(draft, caret)
  const matches = mention && dismissedAt !== mention.start ? rankMembers(mention.query, members) : []
  const suggesting = matches.length > 0
  const selected = Math.min(activeIndex, Math.max(matches.length - 1, 0))
  useLayoutEffect(() => {
    if (pendingCaret.current !== null && textareaRef.current) {
      textareaRef.current.setSelectionRange(pendingCaret.current, pendingCaret.current)
      pendingCaret.current = null
      if (pendingFocus.current) { textareaRef.current.focus(); pendingFocus.current = false }
    }
  }, [draft])

  /** Inserts an emoji at the caret (or over the selection) and returns focus to the text field. */
  function insertEmoji(emoji: string) {
    const box = textareaRef.current
    const start = box?.selectionStart ?? draft.length
    const end = box?.selectionEnd ?? start
    const next = draft.slice(0, start) + emoji + draft.slice(end)
    if (next.length > 4000) return
    setDraft(next)
    onTyping(true)
    const position = start + emoji.length
    setCaret(position)
    pendingCaret.current = position
    pendingFocus.current = true
  }

  function chooseMention(member: User) {
    if (!mention) return
    const next = insertMention(draft, mention, member.username)
    if (next.text.length > 4000) return
    setDraft(next.text)
    setCaret(next.caret)
    setActiveIndex(0)
    pendingCaret.current = next.caret
    onTyping(true)
  }

  useEffect(() => () => {
    typingCallback.current(false)
    activeUploads.current.clear()
    for (const xhr of xhrs.current.values()) xhr.abort()
    for (const id of attachmentIds.current.values()) void api(`/api/v1/attachments/${id}`, { method: 'DELETE' }).catch(() => {})
  }, [])

  async function uploadFile(file: File) {
    const localId = crypto.randomUUID()
    activeUploads.current.add(localId)
    setUploads((current) => [...current, { localId, name: file.name, size: file.size, progress: 0, status: 'uploading' }])
    let stage = 'starting the upload'
    try {
      const reservation = await api<{ attachment_id: string; upload_url: string; required_content_type: string }>(`/api/v1/conversations/${conversationId}/attachments`, {
        method: 'POST', body: JSON.stringify({ file_name: file.name, content_type: file.type || 'application/octet-stream', byte_size: file.size, draft: true, thread_root_id: threadRootId }),
      })
      if (!activeUploads.current.has(localId)) {
        void api(`/api/v1/attachments/${reservation.attachment_id}`, { method: 'DELETE' }).catch(() => {})
        return
      }
      attachmentIds.current.set(localId, reservation.attachment_id)
      setUploads((current) => current.map((item) => item.localId === localId ? { ...item, attachmentId: reservation.attachment_id } : item))
      stage = 'sending the file to storage'
      await new Promise<void>((resolve, reject) => {
        const xhr = new XMLHttpRequest()
        xhrs.current.set(localId, xhr)
        xhr.open('PUT', reservation.upload_url)
        xhr.setRequestHeader('Content-Type', reservation.required_content_type)
        xhr.upload.onprogress = (event) => {
          if (event.lengthComputable) setUploads((current) => current.map((item) => item.localId === localId ? { ...item, progress: Math.round(event.loaded * 100 / event.total) } : item))
        }
        xhr.onload = () => xhr.status >= 200 && xhr.status < 300 ? resolve() : reject(new Error(`Upload failed (${xhr.status})`))
        xhr.onerror = () => reject(new Error('Upload failed. Check the storage connection.'))
        xhr.onabort = () => reject(new Error('Upload canceled.'))
        xhr.send(file)
      })
      xhrs.current.delete(localId)
      if (!activeUploads.current.has(localId)) return
      stage = 'verifying the uploaded file'
      await api(`/api/v1/attachments/${reservation.attachment_id}/complete`, { method: 'POST' })
      if (!activeUploads.current.has(localId)) return
      attachmentIds.current.delete(localId)
      setUploads((current) => current.map((item) => item.localId === localId ? { ...item, status: 'ready', progress: 100 } : item))
    } catch (cause) {
      xhrs.current.delete(localId)
      if (!activeUploads.current.has(localId)) return
      setUploads((current) => current.some((item) => item.localId === localId) ? current.map((item) => item.localId === localId ? { ...item, status: 'failed', error: `Problem ${stage}: ${errorMessage(cause, 'Upload failed')}. Remove the file and try again.` } : item) : current)
    }
  }

  function cancelUpload(localId: string) {
    activeUploads.current.delete(localId)
    xhrs.current.get(localId)?.abort()
    xhrs.current.delete(localId)
    const id = attachmentIds.current.get(localId) ?? uploads.find((item) => item.localId === localId)?.attachmentId
    if (id) {
      dismissed.current.add(id)
      void api(`/api/v1/attachments/${id}`, { method: 'DELETE' }).catch(() => {})
    }
    attachmentIds.current.delete(localId)
    setUploads((current) => current.filter((item) => item.localId !== localId))
  }

  /** Starts uploading the files that can be attached and explains, in a status line, about any that cannot. */
  function chooseFiles(files: FileList | File[] | null) {
    const picked = Array.from(files ?? [])
    if (picked.length === 0) return
    const allowed = picked.filter((file) => ATTACHABLE_TYPES.has(file.type))
    const room = Math.max(0, MAX_ATTACHMENTS - uploads.length)
    const accepted = allowed.slice(0, room)
    const notes: string[] = []
    if (allowed.length < picked.length) notes.push(`${picked.length - allowed.length === 1 ? 'One file was' : `${picked.length - allowed.length} files were`} not attached: only images, PDFs and text files can be attached.`)
    if (allowed.length > accepted.length) notes.push(`You can attach up to ${MAX_ATTACHMENTS} files to one message.`)
    setAttachNotice(notes.join(' '))
    for (const file of accepted) void uploadFile(file)
  }
  // The latest chooser, for the window-level drop listener below, which is registered only once.
  const chooseFilesRef = useRef(chooseFiles)
  useLayoutEffect(() => { chooseFilesRef.current = chooseFiles })

  useEffect(() => {
    if (!attachNotice) return
    const timer = window.setTimeout(() => setAttachNotice(''), 8000)
    return () => window.clearTimeout(timer)
  }, [attachNotice])

  // Dropping a file anywhere attaches it. The browser's own reaction (opening the file in place of the app) is always
  // cancelled while a conversation is open, even when it is read-only and nothing is attached.
  useEffect(() => {
    let depth = 0
    const hasFiles = (event: DragEvent) => Array.from(event.dataTransfer?.types ?? []).includes('Files')
    const onDragEnter = (event: DragEvent) => { if (hasFiles(event)) { event.preventDefault(); depth += 1; if (!readOnly) setDraggingFiles(true) } }
    const onDragOver = (event: DragEvent) => { if (hasFiles(event)) { event.preventDefault(); if (event.dataTransfer) event.dataTransfer.dropEffect = readOnly ? 'none' : 'copy' } }
    const onDragLeave = (event: DragEvent) => { if (hasFiles(event)) { depth = Math.max(0, depth - 1); if (depth === 0) setDraggingFiles(false) } }
    const onDrop = (event: DragEvent) => {
      if (!hasFiles(event)) return
      event.preventDefault()
      depth = 0
      setDraggingFiles(false)
      if (!readOnly) chooseFilesRef.current(event.dataTransfer?.files ?? null)
    }
    window.addEventListener('dragenter', onDragEnter)
    window.addEventListener('dragover', onDragOver)
    window.addEventListener('dragleave', onDragLeave)
    window.addEventListener('drop', onDrop)
    return () => {
      window.removeEventListener('dragenter', onDragEnter)
      window.removeEventListener('dragover', onDragOver)
      window.removeEventListener('dragleave', onDragLeave)
      window.removeEventListener('drop', onDrop)
    }
  }, [readOnly])

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const content = draft.trim()
    const ready = uploads.filter((item) => item.status === 'ready' && item.attachmentId)
    if ((!content && ready.length === 0) || sendingRef.current) return
    const sentDraft = synced.current.current.content
    const sentVersion = synced.editVersion.current
    sendingRef.current = true
    setSending(true)
    onTyping(false)
    try {
      const draftClear = await synced.prepareSend(sentDraft)
      const readyIds = ready.map((item) => item.attachmentId!)
      const clientMessageId = synced.sendId(JSON.stringify([content, readyIds, draftClear?.replyToId ?? null, sendContext ?? null]))
      await onSend(content, readyIds, draftClear, clientMessageId)
      synced.sent(clientMessageId)
      for (const item of ready) { dismissed.current.add(item.attachmentId!); activeUploads.current.delete(item.localId) }
      const sentUploads = new Set(ready.map((item) => item.localId))
      setUploads((current) => current.filter((item) => !sentUploads.has(item.localId)))
      if (synced.editVersion.current === sentVersion && synced.current.current.content === sentDraft) { setDraft(''); synced.updateReply(null); onCancelReply() }
    } catch {
      synced.sendFailed() // Preserve the original text and any edits made while sending.
      sendingRef.current = false
      refreshStored.current() // A file may have been sent or removed on another device.
    }
    finally { sendingRef.current = false; setSending(false) }
  }

  return (
    <form className="message-composer" onSubmit={submit}>
      {synced.status && <p role="status">{synced.status}</p>}
      {synced.conflict && <div className="draft-conflict" role="group" aria-label="Draft conflict"><p>Server draft{synced.conflict.reply_to_message_id ? ' (replying to a message)' : ''}:</p><pre>{synced.conflict.content || '(empty)'}</pre><button type="button" onClick={() => synced.resolve(true)}>Keep my draft</button><button type="button" onClick={() => synced.resolve(false)}>Use server draft</button></div>}
      {synced.recoveries.length > 0 && <details><summary>Recover local drafts ({synced.recoveries.length})</summary>{synced.recoveries.map((item) => <div key={item.key}>{item.reply_to_message_id && <p>Replies to a message</p>}<pre>{item.content || '(empty draft)'}</pre><button type="button" onClick={() => synced.recover(item)}>Restore this draft</button><button type="button" onClick={() => synced.discardRecovery(item)}>Discard saved copy</button></div>)}</details>}
      {synced.replyId && (
        <div className="replying-to">
          <span>{replyTo?.id === synced.replyId ? `Replying to ${replyAuthor}: ${replyTo.content}` : synced.replyPreview ? `Replying to: ${synced.replyPreview}` : 'Replying to a message'}</span>
          <button type="button" onClick={() => { synced.updateReply(null); onCancelReply() }} aria-label="Cancel reply">×</button>
        </div>
      )}
      {uploads.length > 0 && <ul className="attachment-staging" aria-label="Attachments being prepared">
        {uploads.map((item) => <li key={item.localId}>
          <span className="attachment-file-mark" aria-hidden="true">↗</span>
          <span className="attachment-file-copy"><strong>{item.name}</strong><small role={item.status === 'failed' ? 'alert' : undefined}>{(item.size / 1024 / 1024).toFixed(1)} MB · {item.status === 'ready' ? 'Ready' : item.status === 'failed' ? item.error : `Uploading ${item.progress}%`}</small>
            {item.status === 'uploading' && <progress value={item.progress} max="100" aria-label={`Uploading ${item.name}`} />}
          </span>
          <button type="button" className="attachment-cancel" onClick={() => cancelUpload(item.localId)} aria-label={`Remove ${item.name}`}>×</button>
        </li>)}
      </ul>}
      {uploads.length > 0 && <p className="attach-notice">Unsent files are kept for 24 hours and appear on your other devices.</p>}
      {suggesting && (
        <ul id={listId} className="mention-suggestions" role="listbox" aria-label="Mention a member">
          {matches.map((member, index) => (
            <li key={member.id} id={`${listId}-${index}`} role="option" aria-selected={index === selected} className={index === selected ? 'selected' : ''}
              onMouseDown={(event) => { event.preventDefault(); chooseMention(member) }}>
              <span className="mention-avatar" aria-hidden="true">{initial(member.username)}</span>@{member.username}
            </li>
          ))}
        </ul>
      )}
      <span className="visually-hidden" role="status">{suggesting ? `${matches.length} ${matches.length === 1 ? 'member' : 'members'} to mention. Use the up and down arrow keys, then Enter to choose.` : ''}</span>
      <textarea
        ref={textareaRef} aria-controls={suggesting ? listId : undefined} aria-activedescendant={suggesting ? `${listId}-${selected}` : undefined}
        aria-label="Write a message" placeholder={placeholder} disabled={readOnly} rows={1} maxLength={4000} value={draft}
        onChange={(event) => {
          const value = event.target.value
          setDraft(value)
          onTyping(Boolean(value.trim()))
          const position = event.target.selectionStart
          setCaret(position)
          setActiveIndex(0)
          if (findMentionQuery(value, position)?.start !== dismissedAt) setDismissedAt(null)
        }}
        onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
        onPaste={(event) => {
          // A pasted screenshot or file becomes an attachment; if the clipboard also carries text (a copied spreadsheet range, say) the text wins.
          const files = Array.from(event.clipboardData?.files ?? [])
          if (files.length === 0 || readOnly || event.clipboardData?.getData('text/plain')) return
          event.preventDefault()
          chooseFiles(files)
        }}
        onBlur={() => onTyping(false)}
        onKeyDown={(event) => {
          if (suggesting && mention) {
            if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              event.preventDefault()
              setActiveIndex((selected + (event.key === 'ArrowDown' ? 1 : matches.length - 1)) % matches.length)
              return
            }
            if ((event.key === 'Enter' || event.key === 'Tab') && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
              event.preventDefault()
              const member = matches[selected]
              if (member) chooseMention(member)
              return
            }
            if (event.key === 'Escape') { event.preventDefault(); setDismissedAt(mention.start); return }
          }
          if (event.key === 'Enter' && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit() }
        }}
      />
      {attachNotice && <p className="attach-notice" role="status">{attachNotice}</p>}
      {draggingFiles && createPortal(<div className="drop-overlay" aria-hidden="true"><span>Drop files to attach</span></div>, document.body)}
      <div className="composer-footer">
        <span className="composer-hint"><kbd>Enter</kbd> to send <span className="dot-separator">·</span> <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line</span>
        <div className="composer-actions">
          <EmojiPicker onPick={insertEmoji} disabled={readOnly} />
          <label className="attach-button" aria-label="Add attachments">Attach<input type="file" multiple accept="image/png,image/jpeg,image/gif,image/webp,application/pdf,text/plain" disabled={readOnly || uploads.length >= 10} onChange={(event) => { chooseFiles(event.currentTarget.files); event.currentTarget.value = '' }} /></label>
          <button className="send-button" disabled={sending || (!draft.trim() && !uploads.some((item) => item.status === 'ready')) || readOnly || uploads.some((item) => item.status === 'uploading' || item.status === 'failed')} aria-label="Send message">↑</button>
        </div>
      </div>
    </form>
  )
}
