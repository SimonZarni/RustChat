import { useCallback, useEffect, useRef, useState, type Dispatch, type FormEvent, type SetStateAction } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, errorMessage } from '../../lib/api'
import type { Category, Channel, CommunityInvite, CommunityRole, User } from '../../types'
import { WebhooksPanel } from './WebhooksPanel'

type ErrorProps = { onError: (message: string) => void }

export function InvitesSection({ communityId, invites, setInvites, onInviteRevoked, onError }: ErrorProps & {
  communityId: string
  invites: CommunityInvite[]
  setInvites: Dispatch<SetStateAction<CommunityInvite[]>>
  onInviteRevoked: () => void
}) {
  async function revoke(invite: CommunityInvite) {
    if (invite.revoked_at) return
    try {
      await api(`/api/v1/communities/${communityId}/invites/${invite.id}`, { method: 'DELETE' })
      setInvites((current) => current.map((item) => item.id === invite.id ? { ...item, revoked_at: new Date().toISOString() } : item))
      onInviteRevoked()
    } catch (cause) { onError(errorMessage(cause, 'Could not revoke invite')) }
  }

  const [now] = useState(() => Date.now())
  const status = (invite: CommunityInvite) => invite.revoked_at ? 'Revoked'
    : invite.expires_at && Date.parse(invite.expires_at) <= now ? 'Expired'
      : invite.max_uses !== null && invite.use_count >= invite.max_uses ? 'Used up' : 'Active'

  return (
    <section className="manager-section">
      <h3>Invitations</h3>
      {invites.length === 0 ? <p className="muted">No invitations have been created.</p> : invites.map((invite) => (
        <div className="manager-row" key={invite.id}>
          <span>{status(invite)} · {invite.use_count}{invite.max_uses === null ? '' : `/${invite.max_uses}`} uses{invite.expires_at ? ` · expires ${new Date(invite.expires_at).toLocaleDateString()}` : ''}</span>
          {!invite.revoked_at && <button type="button" onClick={() => void revoke(invite)}>Revoke</button>}
        </div>
      ))}
    </section>
  )
}

export function CategoriesSection({ communityId, categories, setCategories, setChannels, onError }: ErrorProps & {
  communityId: string
  categories: Category[]
  setCategories: Dispatch<SetStateAction<Category[]>>
  setChannels: Dispatch<SetStateAction<Channel[]>>
}) {
  const dialogs = useDialogs()
  const [newName, setNewName] = useState('')

  async function create(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    try {
      const result = await api<{ category: Category }>(`/api/v1/communities/${communityId}/categories`, { method: 'POST', body: JSON.stringify({ name: newName }) })
      setCategories((current) => [...current, result.category].sort((a, b) => a.position - b.position))
      setNewName('')
    } catch (cause) { onError(errorMessage(cause, 'Could not create category')) }
  }

  async function rename(category: Category) {
    const name = (await dialogs.prompt({ title: 'Rename category', label: 'Category name', initialValue: category.name, maxLength: 64 }))?.trim()
    if (!name) return
    try {
      const result = await api<{ category: Category }>(`/api/v1/communities/${communityId}/categories/${category.id}`, { method: 'PATCH', body: JSON.stringify({ name, position: category.position }) })
      setCategories((current) => current.map((item) => item.id === category.id ? result.category : item))
    } catch (cause) { onError(errorMessage(cause, 'Could not rename category')) }
  }

  async function remove(category: Category) {
    if (!await dialogs.confirm({ title: `Delete category ${category.name}?`, detail: 'Its channels will become uncategorized.', confirmLabel: 'Delete', danger: true })) return
    try {
      await api(`/api/v1/communities/${communityId}/categories/${category.id}`, { method: 'DELETE' })
      setCategories((current) => current.filter((item) => item.id !== category.id))
      setChannels((current) => current.map((channel) => channel.category_id === category.id ? { ...channel, category_id: null } : channel))
    } catch (cause) { onError(errorMessage(cause, 'Could not delete category')) }
  }

  return (
    <section className="manager-section">
      <h3>Categories</h3>
      <form className="role-create-form" onSubmit={create}>
        <label>New category<input required maxLength={64} value={newName} onChange={(event) => setNewName(event.target.value)} placeholder="Projects" /></label>
        <button className="outline-button">Create category</button>
      </form>
      {categories.map((category) => (
        <div className="manager-row" key={category.id}>
          <span>{category.name}</span>
          <button type="button" onClick={() => void rename(category)}>Rename</button>
          <button type="button" onClick={() => void remove(category)}>Delete</button>
        </div>
      ))}
    </section>
  )
}

export function ChannelsSection({ communityId, channels, categories, setChannels, onChannelDeleted, onError }: ErrorProps & {
  communityId: string
  channels: Channel[]
  categories: Category[]
  setChannels: Dispatch<SetStateAction<Channel[]>>
  onChannelDeleted: (conversationId: string) => void
}) {
  const dialogs = useDialogs()
  const [slowModeStatus, setSlowModeStatus] = useState('')
  const [webhookChannelId, setWebhookChannelId] = useState<string | null>(null)
  const webhookChannel = channels.find((item) => item.id === webhookChannelId)
  async function update(channel: Channel, changes: Partial<Pick<Channel, 'name' | 'category_id'>>, failure: string) {
    try {
      const updated = await api<{ channel: Channel }>(`/api/v1/communities/${communityId}/channels/${channel.id}`, {
        method: 'PATCH',
        body: JSON.stringify({ name: channel.name, description: channel.description, read_only: channel.read_only, position: channel.position, ...changes }),
      })
      setChannels((current) => current.map((item) => item.id === channel.id ? updated.channel : item))
    } catch (cause) { onError(errorMessage(cause, failure)) }
  }

  async function rename(channel: Channel) {
    const name = await dialogs.prompt({ title: 'Rename channel', label: 'Channel name', initialValue: channel.name, maxLength: 64 })
    if (name === null) return
    await update(channel, { name }, 'Could not rename channel')
  }

  async function slowMode(channel: Channel) {
    try {
      const current = await api<{ seconds: number }>(`/api/v1/communities/${communityId}/channels/${channel.id}/slow-mode`)
      const input = await dialogs.prompt({ title: `Slow mode for #${channel.name}`, label: 'Seconds between messages for each member (0 disables; maximum 21600)', initialValue: String(current.seconds), confirmLabel: 'Save slow mode' })
      if (input === null) return
      const seconds = Number(input.trim())
      if (!input.trim() || !Number.isInteger(seconds) || seconds < 0 || seconds > 21600) { onError('Enter a whole number of seconds between 0 and 21600.'); return }
      await api(`/api/v1/communities/${communityId}/channels/${channel.id}/slow-mode`, { method: 'PUT', body: JSON.stringify({ seconds }) })
      setSlowModeStatus(seconds ? `Slow mode set to ${seconds} seconds for #${channel.name}.` : `Slow mode disabled for #${channel.name}.`)
    } catch (cause) { onError(errorMessage(cause, 'Could not update slow mode')) }
  }

  async function remove(channel: Channel) {
    if (!await dialogs.confirm({ title: `Delete #${channel.name}?`, detail: 'Its message history is deleted for everyone.', confirmLabel: 'Delete', danger: true })) return
    try {
      await api(`/api/v1/communities/${communityId}/channels/${channel.id}`, { method: 'DELETE' })
      setChannels((current) => current.filter((item) => item.id !== channel.id))
      onChannelDeleted(channel.conversation_id)
    } catch (cause) { onError(errorMessage(cause, 'Could not delete channel')) }
  }

  return (
    <section className="manager-section">
      <h3>Channels</h3>
      {slowModeStatus && <p role="status">{slowModeStatus}</p>}
      {channels.length === 0 ? <p className="muted">No channels yet.</p> : channels.map((channel) => (
        <div className="manager-row" key={channel.id}>
          <span>#{channel.name}</span>
          <select aria-label={`Category for ${channel.name}`} value={channel.category_id ?? ''} onChange={(event) => void update(channel, { category_id: event.target.value || null }, 'Could not move channel')}>
            <option value="">Uncategorized</option>
            {categories.map((category) => <option key={category.id} value={category.id}>{category.name}</option>)}
          </select>
          <button type="button" onClick={() => void rename(channel)}>Rename</button>
          {channel.channel_type !== 'voice' && <button type="button" onClick={() => void slowMode(channel)} aria-label={`Slow mode for ${channel.name}`}>Slow mode</button>}
          {channel.channel_type !== 'voice' && channel.channel_type !== 'forum' && <button type="button" onClick={() => setWebhookChannelId(channel.id)} aria-label={`Webhooks for ${channel.name}`}>Webhooks</button>}
          <button type="button" onClick={() => void remove(channel)}>Delete</button>
        </div>
      ))}
      {webhookChannel && <WebhooksPanel key={webhookChannel.id} communityId={communityId} channel={webhookChannel} onClose={() => setWebhookChannelId(null)} onError={onError} />}
    </section>
  )
}

type MemberResult = User & { timed_out?: boolean | null }
type MemberCursor = { username: string; id: string }
type MemberFilters = { q: string; role: string; status: string }
const EMPTY_ROLES: CommunityRole[] = []

export function MembersSection({ communityId, ownerId, currentUserId, members, setMembers, selectedMemberId, onMemberRemoved, onError, searchable = false, roles = EMPTY_ROLES, membersVersion = 0 }: ErrorProps & {
  communityId: string
  ownerId: string | undefined
  currentUserId: string
  members: User[]
  setMembers: Dispatch<SetStateAction<User[]>>
  selectedMemberId: string
  onMemberRemoved: (memberId: string) => void
  searchable?: boolean
  roles?: CommunityRole[]
  membersVersion?: number
}) {
  const dialogs = useDialogs()
  const [status, setStatus] = useState('')
  const [search, setSearch] = useState('')
  const [role, setRole] = useState('')
  const [memberStatus, setMemberStatus] = useState('all')
  const [filters, setFilters] = useState<MemberFilters>({ q: '', role: '', status: 'all' })
  const [results, setResults] = useState<MemberResult[]>([])
  const [cursor, setCursor] = useState<MemberCursor | null>(null)
  const [canManage, setCanManage] = useState(false)
  const [loading, setLoading] = useState(false)
  const [listError, setListError] = useState('')
  const request = useRef(0)
  const load = useCallback(async (before?: MemberCursor) => {
    const generation = ++request.current
    setLoading(true); setListError('')
    try {
      const query = new URLSearchParams({ limit: '50', status: filters.status })
      if (filters.q) query.set('q', filters.q)
      if (filters.role) query.set('role_id', filters.role)
      if (before) { query.set('after_username', before.username); query.set('after_id', before.id) }
      const page = await api<{ members: MemberResult[]; next_cursor: MemberCursor | null; can_manage_members: boolean }>(`/api/v1/communities/${communityId}/members/search?${query}`)
      if (generation !== request.current) return
      if (!Array.isArray(page.members) || typeof page.can_manage_members !== 'boolean') throw new Error('Invalid member list response')
      setResults((current) => before ? [...current, ...page.members.filter((member) => !current.some((old) => old.id === member.id))] : page.members)
      setCursor(page.next_cursor); setCanManage(page.can_manage_members)
    } catch (cause) { if (generation === request.current) setListError(errorMessage(cause, 'Could not load members')) }
    finally { if (generation === request.current) setLoading(false) }
  }, [communityId, filters])
  useEffect(() => {
    if (!searchable) return
    let alive = true
    const requests = request
    void Promise.resolve().then(() => { if (alive) void load() })
    return () => { alive = false; requests.current++ }
  }, [searchable, load, membersVersion])
  function applyFilters(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setResults([]); setCursor(null)
    setFilters({ q: search.trim(), role, status: memberStatus })
  }
  async function remove(member: User) {
    if (!await dialogs.confirm({ title: `Remove ${member.username} from this community?`, confirmLabel: 'Remove', danger: true })) return
    try {
      await api(`/api/v1/communities/${communityId}/members/${member.id}`, { method: 'DELETE' })
      setMembers((current) => current.filter((item) => item.id !== member.id))
      setResults((current) => current.filter((item) => item.id !== member.id))
      if (selectedMemberId === member.id) onMemberRemoved(member.id)
      if (searchable) void load()
    } catch (cause) { onError(errorMessage(cause, 'Could not remove member')) }
  }

  async function ban(member: User) {
    const input = await dialogs.prompt({ title: `Ban ${member.username}`, label: 'Duration in hours (0 for permanent, maximum 8760)', initialValue: '24', confirmLabel: 'Ban member' })
    if (input === null) return
    const hours = Number(input.trim())
    if (!input.trim() || !Number.isInteger(hours) || hours < 0 || hours > 8760) { onError('Enter a whole number of hours between 0 and 8760.'); return }
    try {
      await api(`/api/v1/communities/${communityId}/bans/${member.id}`, { method: 'POST', body: JSON.stringify({ duration_seconds: hours === 0 ? null : hours * 3600 }) })
      setMembers((current) => current.filter((item) => item.id !== member.id))
      setResults((current) => current.filter((item) => item.id !== member.id))
      if (selectedMemberId === member.id) onMemberRemoved(member.id)
      if (searchable) void load()
    } catch (cause) { onError(errorMessage(cause, 'Could not ban member')) }
  }

  async function timeout(member: User) {
    const input = await dialogs.prompt({ title: `Timeout ${member.username}`, label: 'Duration in hours (1–672)', initialValue: '1', confirmLabel: 'Apply timeout' })
    if (input === null) return
    const hours = Number(input.trim())
    if (!input.trim() || !Number.isInteger(hours) || hours < 1 || hours > 672) { onError('Enter a whole number of hours between 1 and 672.'); return }
    try { await api(`/api/v1/communities/${communityId}/timeouts/${member.id}`, { method: 'PUT', body: JSON.stringify({ duration_seconds: hours * 3600 }) }); setResults((current) => current.map((item) => item.id === member.id ? { ...item, timed_out: true } : item)); setStatus(`Timeout applied to ${member.username}.`); if (searchable) void load() }
    catch (cause) { onError(errorMessage(cause, 'Could not apply timeout')) }
  }

  return (
    <section className="manager-section">
      <h3>Members</h3>
      {searchable && <form onSubmit={applyFilters} className="member-search"><label>Find member<input value={search} onChange={(event) => setSearch(event.target.value)} maxLength={32} placeholder="Username" /></label><label>Role<select value={role} onChange={(event) => setRole(event.target.value)}><option value="">All roles</option>{roles.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>{canManage && <label>Member status<select value={memberStatus} onChange={(event) => setMemberStatus(event.target.value)}><option value="all">All members</option><option value="timed_out">Timed out</option></select></label>}<button type="submit" disabled={loading}>Apply member filters</button></form>}
      {searchable && listError && <p role="alert">{listError} <button type="button" onClick={() => void load(cursor ?? undefined)}>Retry</button></p>}
      {searchable && loading && <p role="status">Loading members…</p>}
      {searchable && !loading && !listError && results.length === 0 && <p>No members match these filters.</p>}
      {status && <p role="status">{status}</p>}
      {(searchable ? results : members).map((member) => (
        <div className="manager-row" key={member.id}>
          <span>{member.username}{member.id === ownerId ? ' · owner' : ''}{'timed_out' in member && member.timed_out ? ' · timed out' : ''}</span>
          {member.id !== currentUserId && member.id !== ownerId && <><button type="button" onClick={() => void remove(member)}>Remove</button><button type="button" onClick={() => void ban(member)} aria-label={`Ban ${member.username}`}>Ban</button><button type="button" onClick={() => void timeout(member)} aria-label={`Timeout ${member.username}`}>Timeout</button></>}
        </div>
      ))}
      {searchable && cursor && <button type="button" disabled={loading} onClick={() => void load(cursor)}>Load more members</button>}
    </section>
  )
}
