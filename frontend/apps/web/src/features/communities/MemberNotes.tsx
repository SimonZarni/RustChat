import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'

type Note = { id: string; author_username: string | null; body: string; created_at: string; can_delete: boolean }
type Page = { notes: Note[]; next_cursor: string | null }

/** Private moderator notes. The parent remounts this per member. */
export function MemberNotes({ communityId, memberId, onError }: { communityId: string; memberId: string; onError: (message: string) => void }) {
  const dialogs = useDialogs()
  const path = `/api/v1/communities/${communityId}/members/${memberId}/notes`
  const [notes, setNotes] = useState<Note[] | null>(null)
  const [cursor, setCursor] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const [reload, setReload] = useState(0)
  // Reused while the text is unchanged, so retrying a lost response cannot duplicate a note.
  const noteId = useRef<string | null>(null)

  useEffect(() => {
    let alive = true
    api<Page>(path).then((page) => {
      if (!alive) return
      setNotes(page.notes); setCursor(page.next_cursor); setFailed(false)
    }).catch((cause: unknown) => {
      if (!alive) return
      setFailed(true); onError(errorMessage(cause, 'Could not load moderator notes'))
    })
    return () => { alive = false }
  }, [path, reload, onError])

  async function more(before: string) {
    setBusy(true)
    try {
      const page = await api<Page>(`${path}?before=${encodeURIComponent(before)}`)
      setNotes((current) => [...(current ?? []), ...page.notes.filter((note) => !current?.some((old) => old.id === note.id))])
      setCursor(page.next_cursor)
    } catch (cause) { onError(errorMessage(cause, 'Could not load moderator notes')) }
    finally { setBusy(false) }
  }

  async function add(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const body = draft.trim()
    if (!body) return
    noteId.current ??= crypto.randomUUID()
    setBusy(true)
    try {
      await api(`${path}/${noteId.current}`, { method: 'PUT', body: JSON.stringify({ body }) })
      noteId.current = null
      setDraft('')
      setReload((value) => value + 1)
    } catch (cause) { onError(errorMessage(cause, 'Could not add the note')) }
    finally { setBusy(false) }
  }

  async function remove(note: Note) {
    if (!await dialogs.confirm({ title: 'Delete this note?', detail: 'It is removed for every moderator.', confirmLabel: 'Delete note', danger: true })) return
    setBusy(true)
    try {
      await api(`${path}/${note.id}`, { method: 'DELETE' })
      setNotes((current) => current?.filter((item) => item.id !== note.id) ?? null)
    } catch (cause) { onError(errorMessage(cause, 'Could not delete the note')) }
    finally { setBusy(false) }
  }

  return <>
    <h4>Moderator notes</h4>
    <p>Visible to members who can manage members, never to this person.</p>
    {failed && <p role="alert">Notes could not be loaded. <button type="button" onClick={() => setReload((value) => value + 1)}>Retry notes</button></p>}
    {notes && (notes.length ? <ul aria-label="Moderator notes">{notes.map((note) => <li key={note.id}>
      <p className="moderation-note-body">{note.body}</p>
      <span>{note.author_username ?? 'Unknown moderator'} · <time dateTime={note.created_at}>{new Date(note.created_at).toLocaleString()}</time></span>
      {note.can_delete && <> <button type="button" disabled={busy} onClick={() => void remove(note)}>Delete note</button></>}
    </li>)}</ul> : <p>No notes yet.</p>)}
    {cursor && <button type="button" disabled={busy} onClick={() => void more(cursor)}>Load older notes</button>}
    <form className="stack-form" onSubmit={add}>
      <label>New note<textarea rows={3} maxLength={2000} value={draft} onChange={(event) => { noteId.current = null; setDraft(event.target.value) }} /></label>
      <button type="submit" disabled={busy || !draft.trim()}>Add note</button>
    </form>
  </>
}
