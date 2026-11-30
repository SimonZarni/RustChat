import { useState } from 'react'
import { Dialog } from '../../components/Dialog'
import { highlightMatches } from './highlight'
import { EMPTY_FILTERS, MAX_SEARCH_CHARS, MIN_SEARCH_CHARS, useMessageSearch, type SearchFilters, type SearchHit } from './useMessageSearch'

type Props = {
  /** Conversations the person can pick to narrow the search, and the names shown for direct and group results. */
  conversations: { id: string; label: string }[]
  activeThreadRoot?: string
  onClose: () => void
  onOpen: (hit: SearchHit) => void
}

function hitLabel(hit: SearchHit, labels: Map<string, string>): string {
  if (hit.channel) return `#${hit.channel.name} · ${hit.channel.community_name}`
  return labels.get(hit.conversation_id) ?? hit.conversation_name ?? (hit.conversation_kind === 'group' ? 'Group conversation' : 'Direct message')
}

export function SearchDialog({ conversations, activeThreadRoot, onClose, onOpen }: Props) {
  const [text, setText] = useState('')
  const [filters, setFilters] = useState<SearchFilters>(EMPTY_FILTERS)
  const search = useMessageSearch(text, filters)
  const labels = new Map(conversations.map((item) => [item.id, item.label]))
  const filtered = JSON.stringify(filters) !== JSON.stringify(EMPTY_FILTERS)
  const trimmed = text.trim()

  const status = search.state === 'short'
    ? `Type at least ${MIN_SEARCH_CHARS} characters to search.`
    : search.state === 'loading' ? 'Searching…'
      : search.error ? ''
        : search.results.length === 0 ? 'No messages found.'
          : `${search.results.length}${search.hasMore ? '+' : ''} ${search.results.length === 1 && !search.hasMore ? 'result' : 'results'}`

  return (
    <Dialog className="search-dialog" titleId="search-title" closeLabel="Close search" onClose={onClose} closeOnBackdrop>
      <p className="eyebrow">SEARCH</p>
      <h2 id="search-title">Search messages</h2>
      <form className="search-form" role="search" onSubmit={(event) => event.preventDefault()}>
        <label>Search text
          <input type="search" data-autofocus autoComplete="off" maxLength={MAX_SEARCH_CHARS} placeholder="Words in a message" value={text} onChange={(event) => setText(event.target.value)} />
        </label>
        <details className="search-filters" open={filtered || undefined}>
          <summary>Filters{filtered ? ' (on)' : ''}</summary>
          <div className="search-filter-grid">
            <label>Conversation
              <select value={filters.conversationId} onChange={(event) => setFilters({ ...filters, conversationId: event.target.value })}>
                <option value="">All conversations</option>
                {conversations.map((item) => <option key={item.id} value={item.id}>{item.label}</option>)}
              </select>
            </label>
            <label>Thread replies
              <select value={filters.thread ?? 'all'} onChange={(event) => setFilters({ ...filters, thread: event.target.value as 'all' | 'only' | 'exclude', threadRootId: event.target.value === 'exclude' ? '' : filters.threadRootId })}>
                <option value="all">All messages</option><option value="only">Thread replies only</option><option value="exclude">Exclude thread replies</option>
              </select>
            </label>
            {activeThreadRoot && filters.thread !== 'exclude' && <button type="button" className="text-button" onClick={() => setFilters({ ...filters, thread: 'only', threadRootId: activeThreadRoot })}>Search the open thread</button>}
            {filters.thread !== 'exclude' && <label>Thread root ID (optional)
              <input value={filters.threadRootId ?? ''} onChange={(event) => setFilters({ ...filters, threadRootId: event.target.value })} placeholder="Thread message ID" />
            </label>}
            <label>From (username)
              <input autoComplete="off" maxLength={64} placeholder="Anyone" value={filters.from} onChange={(event) => setFilters({ ...filters, from: event.target.value })} />
            </label>
            <label>Since
              <input type="date" value={filters.since} max={filters.until || undefined} onChange={(event) => setFilters({ ...filters, since: event.target.value })} />
            </label>
            <label>Until
              <input type="date" value={filters.until} min={filters.since || undefined} onChange={(event) => setFilters({ ...filters, until: event.target.value })} />
            </label>
          </div>
          {filtered && <button type="button" className="text-button" onClick={() => setFilters(EMPTY_FILTERS)}>Clear filters</button>}
        </details>
      </form>
      <p className="search-status" role="status" aria-live="polite">{status}</p>
      {search.error && <p className="notice error" role="alert">{search.error}</p>}
      {search.results.length > 0 && (
        <ul className="search-results" aria-label="Search results" aria-busy={search.state === 'loading'}>
          {search.results.map((hit) => (
            <li key={hit.message_id}>
              <button type="button" className="search-result" onClick={() => onOpen(hit)}>
                <span className="search-result-meta">
                  <strong>{hitLabel(hit, labels)}</strong>
                  <span>{hit.sender_username} · <time dateTime={hit.created_at}>{new Date(hit.created_at).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })}</time>{hit.edited_at ? ' · edited' : ''}</span>
                </span>
                <span className="search-snippet">{highlightMatches(hit.snippet, trimmed)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {search.hasMore && <button type="button" className="outline-button search-more" disabled={search.loadingMore} onClick={() => void search.loadMore()}>{search.loadingMore ? 'Loading…' : 'Show more results'}</button>}
    </Dialog>
  )
}
