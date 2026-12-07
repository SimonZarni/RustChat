import { useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../lib/api'
import type { User } from '../../types'

type Cursor = { username: string; id: string }
type Props<T> = { communityId: string; label: string; selected: T | null; onSelect: (member: T) => void; excludeId?: string; searchPath?: string; describe?: (member: T) => string }
export function MemberPicker<T extends { id: string; username: string } = User>({ communityId, label, selected, onSelect, excludeId, searchPath, describe = () => '' }: Props<T>) {
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<T[]>([])
  const [cursor, setCursor] = useState<Cursor | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [searched, setSearched] = useState(false)
  const generation = useRef(0)
  useEffect(() => { const requests = generation; return () => { requests.current++ } }, [communityId])
  async function search(after?: Cursor) {
    const request = ++generation.current
    setLoading(true); setError('')
    try {
      const params = new URLSearchParams({ q: query.trim(), limit: '50' })
      if (after) { params.set('after_username', after.username); params.set('after_id', after.id) }
      const page = await api<{ members: T[]; next_cursor: Cursor | null }>(`${searchPath ?? `/api/v1/communities/${communityId}/members/search`}?${params}`)
      if (generation.current !== request) return
      if (!Array.isArray(page.members)) throw new Error('Invalid member search response')
      setResults((current) => after ? [...current, ...page.members.filter((member) => !current.some((old) => old.id === member.id))] : page.members)
      setCursor(page.next_cursor); setSearched(true)
    } catch (cause) { if (generation.current === request) setError(errorMessage(cause, 'Could not search members')) }
    finally { if (generation.current === request) setLoading(false) }
  }
  return <div className="member-picker">
    <label>{label}<input value={query} maxLength={32} onChange={(event) => { generation.current++; setQuery(event.target.value); setResults([]); setCursor(null); setLoading(false); setError(''); setSearched(false) }} placeholder="Search username" /></label>
    <button type="button" disabled={loading} onClick={() => void search()}>{loading ? 'Searching…' : 'Search members'}</button>
    {selected && <p>Selected: {selected.username}{describe(selected)}</p>}
    {error && <p role="alert">{error} <button type="button" onClick={() => void search()}>Retry</button></p>}
    {searched && !loading && !error && results.length === 0 && !cursor && <p>No matching members.</p>}
    {results.filter((member) => member.id !== excludeId).map((member) => <button type="button" key={member.id} onClick={() => { generation.current++; setLoading(false); onSelect(member); setResults([]); setCursor(null); setSearched(false) }}>Select {member.username}{describe(member)}</button>)}
    {cursor && <button type="button" disabled={loading} onClick={() => void search(cursor)}>More members</button>}
  </div>
}
