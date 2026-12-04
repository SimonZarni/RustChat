import { useEffect, useRef } from 'react'
import type { Message, User } from '../../types'
import { timeLabel } from '../../lib/format'

export function PinnedMessages({ messages, profiles, onClose, onOpen }: {
  messages: Message[]; profiles: Record<string, User>; onClose: () => void; onOpen: (message: Message) => void
}) {
  const heading = useRef<HTMLHeadingElement>(null)
  const panel = useRef<HTMLElement>(null)
  const opener = useRef(document.activeElement)
  useEffect(() => {
    heading.current?.focus()
    const previous = opener.current
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { event.preventDefault(); onClose(); return }
      if (event.key !== 'Tab' || !panel.current) return
      const items = Array.from(panel.current.querySelectorAll<HTMLElement>('button:not([disabled]), [tabindex="0"]'))
      const first = items[0], last = items.at(-1)
      if (!first || !last) { event.preventDefault(); return }
      if (event.shiftKey && (document.activeElement === first || document.activeElement === heading.current || !panel.current.contains(document.activeElement))) { event.preventDefault(); last.focus() }
      else if (!event.shiftKey && (document.activeElement === last || !panel.current.contains(document.activeElement))) { event.preventDefault(); first.focus() }
    }
    window.addEventListener('keydown', onKey)
    return () => { window.removeEventListener('keydown', onKey); if (previous instanceof HTMLElement && previous.isConnected) previous.focus() }
  }, [onClose])
  return <aside ref={panel} className="pinned-panel" role="dialog" aria-modal="true" aria-labelledby="pinned-heading">
    <header className="thread-header"><h2 id="pinned-heading" ref={heading} tabIndex={-1}>Pinned messages</h2><button type="button" onClick={onClose} aria-label="Close pinned messages">×</button></header>
    {messages.length === 0 ? <p>No pinned messages yet.</p> : <ul className="pinned-list">{messages.map((message) => <li key={message.id}>
      <button type="button" onClick={() => onOpen(message)}>
        <strong>{message.sender_id ? profiles[message.sender_id]?.username ?? 'Member' : message.webhook_name ?? 'Integration'}</strong>
        <small>{timeLabel(message.created_at)}</small>
        <span>{message.content || 'Attachment'}</span>
        {message.thread_root_id && <small>Thread reply</small>}
      </button>
    </li>)}</ul>}
  </aside>
}
