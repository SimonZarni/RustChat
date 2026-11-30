import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { highlightMatches } from './highlight'
import { SearchDialog } from './SearchDialog'
import { buildSearchParams, EMPTY_FILTERS, type SearchHit } from './useMessageSearch'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const hit = (id: string, extra: Partial<SearchHit> = {}): SearchHit => ({
  message_id: id, conversation_id: 'dm-1', conversation_kind: 'direct', conversation_name: null, channel: null, sequence: 3,
  sender_id: 'u2', sender_username: 'chattwo', created_at: '2026-11-28T10:30:00Z', edited_at: null, snippet: 'Lunch at the Harbour cafe', ...extra,
})
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })

describe('buildSearchParams', () => {
  it('trims the text and leaves unused filters out', () => {
    const params = buildSearchParams('  harbour ', EMPTY_FILTERS)
    expect(params.get('q')).toBe('harbour')
    expect(params.get('limit')).toBe('20')
    for (const name of ['conversation_id', 'from', 'since', 'until', 'before']) expect(params.has(name)).toBe(false)
  })

  it('sends filters, strips a leading @ and turns dates into whole local days', () => {
    const params = buildSearchParams('plan', { conversationId: 'dm-1', from: ' @Alice ', since: '2026-03-05', until: '2026-03-07' }, '1700000000000000_abc')
    expect(params.get('conversation_id')).toBe('dm-1')
    expect(params.get('from')).toBe('Alice')
    expect(params.get('since')).toBe(new Date(2026, 2, 5).toISOString())
    // The end date is inclusive, so the exclusive bound is the start of the next day.
    expect(params.get('until')).toBe(new Date(2026, 2, 8).toISOString())
    expect(params.get('before')).toBe('1700000000000000_abc')
  })
})

describe('highlightMatches', () => {
  const render_ = (snippet: string, text: string) => render(<p>{highlightMatches(snippet, text)}</p>)

  it('marks every case-insensitive match', () => {
    const { container } = render_('Harbour harbour HARBOUR', 'harbour')
    expect(Array.from(container.querySelectorAll('mark')).map((mark) => mark.textContent)).toEqual(['Harbour', 'harbour', 'HARBOUR'])
  })

  it('treats the text literally, not as a pattern', () => {
    const { container } = render_('a.b axb 100%', 'a.b')
    expect(Array.from(container.querySelectorAll('mark')).map((mark) => mark.textContent)).toEqual(['a.b'])
    cleanup()
    expect(render_('cost (1+1)', '(1+1)').container.querySelector('mark')?.textContent).toBe('(1+1)')
  })

  it('never turns message text into markup', () => {
    const { container } = render_('<img src=x onerror=alert(1)> harbour', 'harbour')
    expect(container.querySelector('img')).toBeNull()
    expect(container.textContent).toBe('<img src=x onerror=alert(1)> harbour')
  })

  it('handles accents, other scripts and no match', () => {
    expect(render_('Un café crème', 'CAFÉ').container.querySelector('mark')?.textContent).toBe('café')
    cleanup()
    expect(render_('ไปกินข้าวสวัสดีครับ', 'สวัสดี').container.querySelector('mark')?.textContent).toBe('สวัสดี')
    cleanup()
    expect(render_('nothing here', 'zzz').container.querySelector('mark')).toBeNull()
  })
})

describe('SearchDialog', () => {
  const conversations = [{ id: 'dm-1', label: 'chattwo' }, { id: 'g-1', label: 'Planning' }]

  function setup(handler: (url: string) => Response | Promise<Response>) {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => handler(String(input)))
    vi.stubGlobal('fetch', fetchMock)
    const onOpen = vi.fn()
    const onClose = vi.fn()
    render(<SearchDialog conversations={conversations} onClose={onClose} onOpen={onOpen} />)
    return { fetchMock, onOpen, onClose }
  }
  const type = (text: string) => fireEvent.change(screen.getByLabelText('Search text'), { target: { value: text } })

  it('waits for two characters, then shows results with the match highlighted', async () => {
    const { fetchMock } = setup(() => json({ results: [hit('m1'), hit('m2', { snippet: 'harbour again', edited_at: '2026-11-28T11:00:00Z' })], next_cursor: null }))
    expect(screen.getByRole('status')).toHaveTextContent('Type at least 2 characters')
    expect(screen.getByLabelText('Search text')).toHaveFocus()
    type('h')
    await new Promise((resolve) => setTimeout(resolve, 450))
    expect(fetchMock).not.toHaveBeenCalled()
    type('Harbour')
    const results = await screen.findByRole('list', { name: 'Search results' })
    expect(within(results).getAllByRole('button')).toHaveLength(2)
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe('/api/v1/search/messages?q=Harbour&limit=20')
    expect(within(results).getAllByText('Harbour', { selector: 'mark' }).length).toBeGreaterThan(0)
    expect(screen.getByRole('status')).toHaveTextContent('2 results')
    // Direct results are named after their conversation; edited messages say so.
    expect(within(results).getAllByText('chattwo', { selector: 'strong' })).toHaveLength(2)
    expect(within(results).getByText(/edited/)).toBeInTheDocument()
  })

  it('names channel and group results and opens the chosen one', async () => {
    const channelHit = hit('m3', { conversation_id: 'c-1', channel: { id: 'ch', name: 'general', community_id: 'co', community_name: 'Search Club' }, snippet: 'roadmap review' })
    const groupHit = hit('m4', { conversation_id: 'g-1', conversation_kind: 'group', conversation_name: 'Planning', snippet: 'roadmap draft' })
    const { onOpen } = setup(() => json({ results: [channelHit, groupHit], next_cursor: null }))
    type('roadmap')
    expect(await screen.findByText('#general · Search Club')).toBeInTheDocument()
    expect(screen.getByText('Planning', { selector: 'strong' })).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: /roadmap draft/ }))
    expect(onOpen).toHaveBeenCalledWith(groupHit)
  })

  it('sends the chosen filters', async () => {
    const { fetchMock } = setup(() => json({ results: [], next_cursor: null }))
    fireEvent.click(screen.getByText('Filters'))
    fireEvent.change(screen.getByLabelText('Conversation'), { target: { value: 'g-1' } })
    fireEvent.change(screen.getByLabelText('From (username)'), { target: { value: '@alice' } })
    fireEvent.change(screen.getByLabelText('Since'), { target: { value: '2026-03-05' } })
    type('budget')
    await screen.findByText('No messages found.')
    const url = new URL(String(fetchMock.mock.calls.at(-1)?.[0]), 'http://localhost')
    expect(url.searchParams.get('conversation_id')).toBe('g-1')
    expect(url.searchParams.get('from')).toBe('alice')
    expect(url.searchParams.get('since')).toBe(new Date(2026, 2, 5).toISOString())
    expect(screen.getByText('Filters (on)')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Clear filters' }))
    expect(screen.getByText('Filters')).toBeInTheDocument()
  })

  it('pages through more results by cursor without repeating any', async () => {
    const { fetchMock } = setup((url) => url.includes('before=cursor-1')
      ? json({ results: [hit('m2'), hit('m3')], next_cursor: null })
      : json({ results: [hit('m1'), hit('m2')], next_cursor: 'cursor-1' }))
    type('harbour')
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('2+ results'))
    fireEvent.click(await screen.findByRole('button', { name: 'Show more results' }))
    await waitFor(() => expect(screen.getAllByRole('button', { name: /Harbour/ })).toHaveLength(3))
    expect(String(fetchMock.mock.calls.at(-1)?.[0])).toContain('before=cursor-1')
    expect(screen.queryByRole('button', { name: 'Show more results' })).not.toBeInTheDocument()
  })

  it('reports a failed search and ignores a slow answer to an older query', async () => {
    let releaseOld: (response: Response) => void = () => {}
    const old = new Promise<Response>((resolve) => { releaseOld = resolve })
    setup((url) => url.includes('q=first') ? old : json({ error: { code: 'INVALID_SEARCH', message: 'Search for 2 to 100 characters.' } }, 422))
    type('first')
    await new Promise((resolve) => setTimeout(resolve, 450))
    type('second')
    expect(await screen.findByRole('alert')).toHaveTextContent('Search for 2 to 100 characters.')
    releaseOld(json({ results: [hit('stale', { snippet: 'stale answer' })], next_cursor: null }))
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(screen.queryByText(/stale answer/)).not.toBeInTheDocument()
  })
})


it('includes the selected thread search filters in the API request', () => {
  const params = buildSearchParams('hello', { ...EMPTY_FILTERS, thread: 'only', threadRootId: 'root-id' })
  expect(params.get('thread')).toBe('only')
  expect(params.get('thread_root_id')).toBe('root-id')
  expect(buildSearchParams('hello', { ...EMPTY_FILTERS, thread: 'exclude' }).get('thread')).toBe('exclude')
})
