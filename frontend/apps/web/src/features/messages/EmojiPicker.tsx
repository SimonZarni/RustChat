import { useEffect, useRef, useState } from 'react'
import { EMOJI_GROUPS, readRecentEmoji, rememberEmoji, searchEmoji, type EmojiEntry, type EmojiGroup } from '../../lib/emoji'

const COLUMNS = 8

type Props = {
  /** Called with the chosen emoji; the caller inserts it and puts focus back in the text field. */
  onPick: (emoji: string) => void
  disabled?: boolean
}

/**
 * A button that opens a searchable emoji popover. The emoji are one tab stop: arrow keys,
 * Home and End move between them, Enter or Space picks, Escape closes and returns focus to the button.
 */
export function EmojiPicker({ onPick, disabled = false }: Props) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [recent, setRecent] = useState<EmojiEntry[]>([])
  const [active, setActive] = useState(0)
  const wrapper = useRef<HTMLSpanElement | null>(null)
  const toggle = useRef<HTMLButtonElement | null>(null)
  const search = useRef<HTMLInputElement | null>(null)
  const buttons = useRef<(HTMLButtonElement | null)[]>([])

  const searching = query.trim().length > 0
  const sections: EmojiGroup[] = searching
    ? [{ name: 'Results', items: searchEmoji(query) }]
    : [...(recent.length > 0 ? [{ name: 'Recent', items: recent }] : []), ...EMOJI_GROUPS]
  const total = sections.reduce((count, section) => count + section.items.length, 0)

  function openPicker() {
    setRecent(readRecentEmoji())
    setQuery('')
    setActive(0)
    setOpen(true)
  }

  function close(returnFocus: boolean) {
    setOpen(false)
    if (returnFocus) toggle.current?.focus()
  }

  function pick(entry: EmojiEntry) {
    rememberEmoji(entry.emoji)
    setOpen(false)
    onPick(entry.emoji)
  }

  useEffect(() => { if (open) search.current?.focus() }, [open])

  useEffect(() => {
    if (!open) return
    const onPointerDown = (event: PointerEvent) => { if (!wrapper.current?.contains(event.target as Node)) setOpen(false) }
    const onFocusIn = (event: FocusEvent) => { if (!wrapper.current?.contains(event.target as Node)) setOpen(false) }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.stopPropagation()
      setOpen(false)
      toggle.current?.focus()
    }
    document.addEventListener('pointerdown', onPointerDown)
    document.addEventListener('focusin', onFocusIn)
    document.addEventListener('keydown', onKeyDown, true)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      document.removeEventListener('focusin', onFocusIn)
      document.removeEventListener('keydown', onKeyDown, true)
    }
  }, [open])

  function moveTo(index: number) {
    const next = Math.max(0, Math.min(total - 1, index))
    setActive(next)
    buttons.current[next]?.focus()
  }

  function onGridKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    const moves: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: COLUMNS, ArrowUp: -COLUMNS }
    if (event.key in moves) { event.preventDefault(); moveTo(active + moves[event.key]!) }
    else if (event.key === 'Home') { event.preventDefault(); moveTo(0) }
    else if (event.key === 'End') { event.preventDefault(); moveTo(total - 1) }
  }

  let index = -1
  return (
    <span className="emoji-wrapper" ref={wrapper}>
      <button type="button" className="emoji-button" ref={toggle} aria-label="Add emoji" title="Add emoji" aria-haspopup="dialog" aria-expanded={open} disabled={disabled} onClick={() => (open ? close(false) : openPicker())}>
        <span aria-hidden="true">☺</span>
      </button>
      {open && (
        <div className="emoji-picker" role="dialog" aria-label="Emoji picker">
          <input
            ref={search} type="search" aria-label="Search emoji" placeholder="Search emoji" autoComplete="off" value={query}
            onChange={(event) => { setQuery(event.target.value); setActive(0) }}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown') { event.preventDefault(); moveTo(0) }
              else if (event.key === 'Enter') { event.preventDefault(); const first = sections[0]?.items[0]; if (searching && first) pick(first) }
            }}
          />
          <div className="emoji-scroll" onKeyDown={onGridKeyDown}>
            {searching && total === 0 && <p className="emoji-empty" role="status">No emoji found.</p>}
            {sections.map((section) => section.items.length > 0 && (
              <div key={section.name} role="group" aria-label={section.name}>
                <p className="emoji-group-name" aria-hidden="true">{section.name}</p>
                <div className="emoji-grid">
                  {section.items.map((entry) => {
                    index += 1
                    const position = index
                    return (
                      <button
                        key={entry.emoji} type="button" aria-label={entry.name} title={entry.name} tabIndex={position === active ? 0 : -1}
                        ref={(element) => { buttons.current[position] = element }} onClick={() => pick(entry)} onFocus={() => setActive(position)}
                      >{entry.emoji}</button>
                    )
                  })}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </span>
  )
}
