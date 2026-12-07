import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { DialogsContext } from '../../components/dialogs-context'
import { MemberPicker } from './MemberPicker'
import { RolesSection } from './RolesSection'
afterEach(() => { cleanup(); vi.unstubAllGlobals() })
const roles = [{ id: 'r1', community_id: 'c1', name: 'Helpers', position: 1, permissions: 193, is_default: false }]
const user = { id: 'u1', username: 'alice', created_at: '2026-01-01T00:00:00Z' }
it('searches bounded member pages and selects a result', async () => {
 const fetchMock = vi.fn(async (url: string) => new Response(JSON.stringify(url.includes('after_id=') ? { members: [user], next_cursor: null } : { members: [], next_cursor: {username:'a',id:'id1'} })))
 vi.stubGlobal('fetch',fetchMock)
 const selected=vi.fn()
 render(<MemberPicker communityId="c1" label="Find member" selected={null} onSelect={selected} />)
 fireEvent.change(screen.getByLabelText('Find member'),{target:{value:'ali'}})
 fireEvent.click(screen.getByRole('button',{name:'Search members'}))
 fireEvent.click(await screen.findByRole('button',{name:'More members'}))
 fireEvent.click(await screen.findByRole('button',{name:'Select alice'}))
 expect(selected).toHaveBeenCalledWith(user)
 expect(fetchMock).toHaveBeenCalledWith(expect.stringContaining('q=ali&limit=50'),expect.anything())
})
it('explains permissions and saves named channel overrides including voice', async () => {
 const fetchMock=vi.fn(async (url: string, init?: RequestInit) => init?.method === 'PUT' ? new Response(null,{status:204}) : new Response(JSON.stringify(url.includes('/members/') ? {role_ids:['r1']} : {allow:64,deny:128,revision:3}))); vi.stubGlobal('fetch',fetchMock)
 render(<DialogsContext.Provider value={{confirm:async()=>true,prompt:async()=>null}}><RolesSection communityId="c1" currentUserId="owner" roles={roles} setRoles={vi.fn()} selectedMember={user} onSelectMember={vi.fn()} channels={[{id:'ch1',community_id:'c1',conversation_id:'co',name:'general',position:0,created_at:user.created_at} as never]} selectedRoleId="r1" setSelectedRoleId={vi.fn()} selectedMemberId="u1" setSelectedMemberId={vi.fn()} overrideChannelId="ch1" setOverrideChannelId={vi.fn()} onError={vi.fn()} /></DialogsContext.Provider>)
 expect(screen.getByText(/channel denies take precedence/i)).toBeInTheDocument()
 const form=screen.getByText('Channel permission override').closest('form')!
 fireEvent.change(within(form).getByLabelText('Role'),{target:{value:'r1'}})
 await waitFor(() => expect(within(form).getByLabelText('Connect to voice')).toBeEnabled())
 expect(await screen.findByText('Assigned roles: Helpers')).toBeInTheDocument()
 expect(within(form).getByLabelText('Send messages')).toHaveValue('allow')
 expect(within(form).getByLabelText('Read messages')).toHaveValue('deny')
 fireEvent.change(within(form).getByLabelText('Connect to voice'),{target:{value:'allow'}})
 fireEvent.change(within(form).getByLabelText('Read messages'),{target:{value:'deny'}})
 fireEvent.click(within(form).getByRole('button',{name:'Save override'}))
 await waitFor(()=>expect(fetchMock).toHaveBeenCalledWith('/api/v1/channels/ch1/permissions/r1',expect.objectContaining({method:'PUT',body:JSON.stringify({allow:576,deny:128,expected_revision:3})})))
})

it('reports a failed member search and allows retry', async () => {
 let failure = true
 vi.stubGlobal('fetch', vi.fn(async () => failure ? new Response('{}', { status: 500 }) : new Response(JSON.stringify({members: [user], next_cursor: null}))))
 render(<MemberPicker communityId="c1" label="Find member" selected={null} onSelect={vi.fn()} />)
 fireEvent.click(screen.getByRole('button', { name: 'Search members' }))
 expect(await screen.findByRole('alert')).toBeInTheDocument()
 failure = false
 fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
 expect(await screen.findByRole('button', { name: 'Select alice' })).toBeInTheDocument()
})

it('keeps overrides disabled when loading fails', async () => {
 vi.stubGlobal('fetch', vi.fn(async (url: string) => url.includes('/members/') ? new Response(JSON.stringify({role_ids:[]})) : new Response('{}',{status:500})))
 render(<DialogsContext.Provider value={{confirm:async()=>true,prompt:async()=>null}}><RolesSection communityId="c1" currentUserId="owner" roles={roles} setRoles={vi.fn()} selectedMember={user} onSelectMember={vi.fn()} channels={[{id:'ch1',name:'general'} as never]} selectedRoleId="r1" setSelectedRoleId={vi.fn()} selectedMemberId="u1" setSelectedMemberId={vi.fn()} overrideChannelId="ch1" setOverrideChannelId={vi.fn()} onError={vi.fn()} /></DialogsContext.Provider>)
 const form=screen.getByText('Channel permission override').closest('form')!
 fireEvent.change(within(form).getByLabelText('Role'),{target:{value:'r1'}})
 expect(await within(form).findByRole('alert')).toBeInTheDocument()
 expect(within(form).getByRole('button',{name:'Save override'})).toBeDisabled()
})

it('preserves unsaved selections on a conflict and reloads only on request', async () => {
 let reads = 0
 const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
   if (url.includes('/members/')) return new Response(JSON.stringify({role_ids:[]}))
   if (init?.method === 'PUT') return new Response(JSON.stringify({error:{code:'CHANNEL_OVERRIDE_CONFLICT'}}),{status:409})
   reads++
   return new Response(JSON.stringify(reads === 1 ? {allow:64,deny:0,revision:1} : {allow:0,deny:128,revision:2}))
 })
 vi.stubGlobal('fetch',fetchMock)
 render(<DialogsContext.Provider value={{confirm:async()=>true,prompt:async()=>null}}><RolesSection communityId="c1" currentUserId="owner" roles={roles} setRoles={vi.fn()} selectedMember={user} onSelectMember={vi.fn()} channels={[{id:'ch1',name:'general'} as never]} selectedRoleId="r1" setSelectedRoleId={vi.fn()} selectedMemberId="u1" setSelectedMemberId={vi.fn()} overrideChannelId="ch1" setOverrideChannelId={vi.fn()} onError={vi.fn()} /></DialogsContext.Provider>)
 const form=screen.getByText('Channel permission override').closest('form')!
 fireEvent.change(within(form).getByLabelText('Role'),{target:{value:'r1'}})
 await waitFor(() => expect(within(form).getByLabelText('Connect to voice')).toBeEnabled())
 fireEvent.change(within(form).getByLabelText('Connect to voice'),{target:{value:'allow'}})
 fireEvent.click(within(form).getByRole('button',{name:'Save override'}))
 expect(await within(form).findByRole('alert')).toHaveTextContent('changed elsewhere')
 expect(within(form).getByLabelText('Connect to voice')).toHaveValue('allow')
 expect(within(form).getByRole('button',{name:'Save override'})).toBeDisabled()
 fireEvent.click(within(form).getByRole('button',{name:'Reload override'}))
 await waitFor(() => expect(within(form).getByLabelText('Read messages')).toHaveValue('deny'))
 expect(within(form).getByLabelText('Connect to voice')).toHaveValue('inherit')
})
