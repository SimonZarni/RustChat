import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { ModerationHistory } from './ModerationHistory'
afterEach(() => { cleanup(); vi.unstubAllGlobals() })
it('loads and pages a selected member’s moderation records without message content', async () => {
 const fetchMock=vi.fn(async (url:string) => new Response(JSON.stringify(url.includes('before=') ? {entries:[{id:'2',event_type:'member.banned',created_at:'2026-01-01T00:00:00Z',details:{}}],next_cursor:null} : {entries:[{id:'1',event_type:'spam.message_blocked',created_at:'2026-01-02T00:00:00Z',details:{reason:'repeated messages',count:3}}],next_cursor:'cursor'}),{status:200}))
 vi.stubGlobal('fetch',fetchMock)
 render(<ModerationHistory communityId="c1" members={[{id:'u1',username:'alice',created_at:'2026-01-01T00:00:00Z'}]} onError={vi.fn()} />)
 fireEvent.change(screen.getByLabelText('Current member'),{target:{value:'u1'}})
 fireEvent.click(screen.getByRole('button',{name:'Load history'}))
 await screen.findByText(/repeated messages/)
 fireEvent.click(screen.getByRole('button',{name:'Load more history'}))
 await screen.findByText('Member banned')
 expect(fetchMock).toHaveBeenCalledWith('/api/v1/communities/c1/members/u1/moderation-history?before=cursor',expect.anything())
})
