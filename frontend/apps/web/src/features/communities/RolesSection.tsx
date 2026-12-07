import { useEffect, useState, type Dispatch, type FormEvent, type SetStateAction } from 'react'
import { useDialogs } from '../../components/dialogs-context'
import { api, ApiRequestError, errorMessage } from '../../lib/api'
import { ROLE_PERMISSIONS } from '../../lib/permissions'
import type { Channel, CommunityRole, User } from '../../types'
import { MemberPicker } from './MemberPicker'

type Props = {
  communityId: string
  currentUserId: string
  roles: CommunityRole[]
  setRoles: Dispatch<SetStateAction<CommunityRole[]>>
  selectedMember: User | null
  onSelectMember: (member: User) => void
  channels: Channel[]
  selectedRoleId: string
  setSelectedRoleId: (id: string) => void
  selectedMemberId: string
  setSelectedMemberId: (id: string) => void
  overrideChannelId: string
  setOverrideChannelId: (id: string) => void
  onError: (message: string) => void
}

function PermissionGrid({ value, onToggle }: { value: number; onToggle: (bit: number, checked: boolean) => void }) {
  return (
    <div className="permission-grid">
      {ROLE_PERMISSIONS.map(([label, bit]) => (
        <label key={bit}><input type="checkbox" checked={(value & bit) !== 0} onChange={(event) => onToggle(bit, event.target.checked)} />{label}</label>
      ))}
    </div>
  )
}

export function RolesSection({
  communityId, currentUserId, roles, setRoles, selectedMember, onSelectMember, channels,
  selectedRoleId, setSelectedRoleId, selectedMemberId,
  overrideChannelId, setOverrideChannelId, onError,
}: Props) {
  const dialogs = useDialogs()
  const [newName, setNewName] = useState('')
  const [newPermissions, setNewPermissions] = useState(193)
  const [overrideAllow, setOverrideAllow] = useState(0)
  const [overrideDeny, setOverrideDeny] = useState(0)
  const [overrideRoleId, setOverrideRoleId] = useState('')
  const [status, setStatus] = useState('')
  const [assigned, setAssigned] = useState<string[] | null>(null)
  const [assignedFor, setAssignedFor] = useState('')
  const [loadedOverrideKey, setLoadedOverrideKey] = useState('')
  const [assignedError, setAssignedError] = useState('')
  const [overrideReady, setOverrideReady] = useState(false)
  const [savingOverride, setSavingOverride] = useState(false)
  const [overrideRevision, setOverrideRevision] = useState(0)
  const [overrideError, setOverrideError] = useState('')
  const [reloadRoles, setReloadRoles] = useState(0)
  const [reloadOverride, setReloadOverride] = useState(0)
  useEffect(() => {
    if (!selectedMemberId) return
    let alive = true
    api<{ role_ids: string[] }>(`/api/v1/communities/${communityId}/members/${selectedMemberId}/roles`)
      .then((result) => { if (alive) { if (!Array.isArray(result.role_ids)) throw new Error('Invalid role response'); setAssigned(result.role_ids); setAssignedFor(selectedMemberId); setAssignedError('') } })
      .catch((cause: unknown) => { if (alive) { setAssigned(null); setAssignedError(errorMessage(cause, 'Could not load member roles')) } })
    return () => { alive = false }
  }, [communityId, selectedMemberId, reloadRoles])
  useEffect(() => {
    if (!overrideRoleId || !overrideChannelId) return
    let alive = true
    api<{ allow: number; deny: number; revision: number }>(`/api/v1/channels/${overrideChannelId}/permissions/${overrideRoleId}`)
      .then((result) => { if (alive) { if (!Number.isInteger(result.allow) || !Number.isInteger(result.deny) || !Number.isSafeInteger(result.revision) || result.revision < 0) throw new Error('Invalid override response'); setOverrideAllow(result.allow); setOverrideDeny(result.deny); setOverrideRevision(result.revision); setOverrideReady(true); setLoadedOverrideKey(`${overrideChannelId}:${overrideRoleId}`); setOverrideError('') } })
      .catch((cause: unknown) => { if (alive) { setOverrideReady(false); setOverrideError(errorMessage(cause, 'Could not load channel override')) } })
    return () => { alive = false }
  }, [overrideChannelId, overrideRoleId, reloadOverride])

  const editRole = (id: string, change: (role: CommunityRole) => CommunityRole) =>
    setRoles((current) => current.map((item) => item.id === id ? change(item) : item))

  async function create(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    try {
      const result = await api<{ role: CommunityRole }>(`/api/v1/communities/${communityId}/roles`, { method: 'POST', body: JSON.stringify({ name: newName, permissions: newPermissions }) })
      setRoles((current) => [...current, result.role].sort((a, b) => a.position - b.position))
      setSelectedRoleId(result.role.id)
      setNewName('')
    } catch (cause) { onError(errorMessage(cause, 'Could not create role')) }
  }

  async function save(role: CommunityRole) {
    if (role.is_default) return
    try {
      const result = await api<{ role: CommunityRole }>(`/api/v1/communities/${communityId}/roles/${role.id}`, { method: 'PATCH', body: JSON.stringify({ name: role.name, permissions: role.permissions, position: role.position }) })
      setRoles((current) => current.map((item) => item.id === role.id ? result.role : item))
    } catch (cause) { onError(errorMessage(cause, 'Could not update role')) }
  }

  async function remove(role: CommunityRole) {
    if (role.is_default || !await dialogs.confirm({ title: `Delete the ${role.name} role?`, detail: 'Members lose the permissions it granted.', confirmLabel: 'Delete role', danger: true })) return
    try {
      await api(`/api/v1/communities/${communityId}/roles/${role.id}`, { method: 'DELETE' })
      setRoles((current) => current.filter((item) => item.id !== role.id))
      if (selectedRoleId === role.id) setSelectedRoleId('')
    } catch (cause) { onError(errorMessage(cause, 'Could not delete role')) }
  }

  async function assign(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!selectedRoleId || !selectedMemberId) return
    try {
      await api(`/api/v1/communities/${communityId}/members/${selectedMemberId}/roles/${selectedRoleId}`, { method: 'POST' })
      setStatus('Role assigned.'); setAssigned(null); setReloadRoles((v) => v + 1)
    } catch (cause) { onError(errorMessage(cause, 'Could not assign role')) }
  }

  async function unassign() {
    if (!selectedMemberId || !selectedRoleId) return
    try {
      await api(`/api/v1/communities/${communityId}/members/${selectedMemberId}/roles/${selectedRoleId}`, { method: 'DELETE' })
      setStatus('Role removed.'); setAssigned(null); setReloadRoles((v) => v + 1)
    } catch (cause) { onError(errorMessage(cause, 'Could not remove role')) }
  }

  async function saveOverride(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (savingOverride || !overrideRoleId || !overrideChannelId || !overrideReady || loadedOverrideKey !== `${overrideChannelId}:${overrideRoleId}`) return
    if (!await dialogs.confirm({ title: 'Replace channel permissions?', detail: 'This replaces any existing override for the selected role and channel.', confirmLabel: 'Replace override' })) return
    setSavingOverride(true)
    try {
      await api(`/api/v1/channels/${overrideChannelId}/permissions/${overrideRoleId}`, { method: 'PUT', body: JSON.stringify({ allow: overrideAllow, deny: overrideDeny, expected_revision: overrideRevision }) })
      setOverrideRevision((revision) => revision + 1); setStatus('Channel override saved.')
    } catch (cause) { if (cause instanceof ApiRequestError && cause.code === 'CHANNEL_OVERRIDE_CONFLICT') { setOverrideReady(false); setOverrideError('Channel permissions changed elsewhere. Reload to see the latest settings before saving. Your unsaved selections will be replaced when you reload.') } else onError(errorMessage(cause, 'Could not update channel permissions')) }
    finally { setSavingOverride(false) }
  }

  const roleOptions = roles.map((role) => <option key={role.id} value={role.id}>{role.name}</option>)
  function resetOverride() { setOverrideReady(false); setOverrideError(''); setOverrideAllow(0); setOverrideDeny(0) }

  return (
    <section className="manager-section">
      <h3>Roles and permissions</h3>
      <p>Each member receives the combined permissions of their roles. Lower position numbers rank higher. Delegated managers can manage only roles below their own rank. Editing roles requires Manage roles and cannot grant permissions the manager does not hold. Assigning roles requires Manage members. Owners can manage all roles.</p>
      <details><summary>What each permission allows</summary><ul>
        <li>View community: access the community and its channels.</li><li>Manage community: access community management functions such as audit history; some settings remain owner-only.</li><li>Manage channels: create and manage channels and their settings.</li><li>Manage roles: create and edit roles within your rank.</li><li>Manage members: review reports and manage members, bans and timeouts.</li><li>Create invites: create and manage community invitations.</li><li>Send messages: send messages in text channels.</li><li>Read messages: read channel history.</li><li>Manage messages: moderate messages and pins.</li><li>Connect to voice: join voice channels.</li>
      </ul></details>
      {status && <p role="status">{status}</p>}
      <form className="role-create-form" onSubmit={create}>
        <label>New role<input required minLength={2} maxLength={32} value={newName} onChange={(event) => setNewName(event.target.value)} /></label>
        <PermissionGrid value={newPermissions} onToggle={(bit, checked) => setNewPermissions((current) => checked ? current | bit : current & ~bit)} />
        <button className="outline-button">Create role</button>
      </form>
      {roles.map((role) => (
        <article className="role-editor" key={role.id}>
          <div className="role-editor-heading">
            <strong>{role.name}{role.is_default ? ' · default' : ''}</strong>
            {!role.is_default && <>
              <button type="button" onClick={() => void save(role)}>Save role</button>
              <button type="button" onClick={() => void remove(role)}>Delete role</button>
            </>}
          </div>
          {!role.is_default && <>
            <label>Role name<input value={role.name} maxLength={32} onChange={(event) => editRole(role.id, (item) => ({ ...item, name: event.target.value }))} /></label>
            <label>Position<input type="number" min={1} value={role.position} onChange={(event) => editRole(role.id, (item) => ({ ...item, position: Number(event.target.value) }))} /></label>
            <PermissionGrid value={role.permissions} onToggle={(bit, checked) => editRole(role.id, (item) => ({ ...item, permissions: checked ? item.permissions | bit : item.permissions & ~bit }))} />
          </>}
        </article>
      ))}
      <form className="role-assign-form" onSubmit={assign}>
        <h4>Assign a role</h4>
        <MemberPicker communityId={communityId} label="Find member for role" selected={selectedMember} onSelect={(member) => { if (member.id !== selectedMemberId) { setAssigned(null); setAssignedError('') } onSelectMember(member) }} excludeId={currentUserId} />
        {selectedMemberId && (assignedError ? <p role="alert">{assignedError} <button type="button" onClick={() => setReloadRoles((v) => v + 1)}>Retry roles</button></p> : assigned === null || assignedFor !== selectedMemberId ? <p>Loading assigned roles...</p> : <p>Assigned roles: {roles.filter((role) => assigned.includes(role.id)).map((role) => role.name).join(', ') || 'None'}</p>)}
        <p>Choose a member and role. Assignment changes are checked by the server against role hierarchy.</p>
        <label>Role<select required value={selectedRoleId} onChange={(event) => setSelectedRoleId(event.target.value)}><option value="">Choose role</option>{roles.filter((role) => !role.is_default).map((role) => <option key={role.id} value={role.id}>{role.name}</option>)}</select></label>
        <button className="outline-button" disabled={!assigned || assignedFor !== selectedMemberId || !selectedMemberId || !selectedRoleId || roles.find((role) => role.id === selectedRoleId)?.is_default || assigned.includes(selectedRoleId)}>Assign role</button>
        <button type="button" className="outline-button" disabled={!assigned || assignedFor !== selectedMemberId || !selectedMemberId || !selectedRoleId || roles.find((role) => role.id === selectedRoleId)?.is_default || !assigned.includes(selectedRoleId)} onClick={() => void unassign()}>Remove role</button>
      </form>
      <form className="role-assign-form" onSubmit={saveOverride}>
        <h4>Channel permission override</h4>
        <label>Channel
          <select required disabled={savingOverride} value={overrideChannelId} onChange={(event) => { setOverrideChannelId(event.target.value); resetOverride() }}>
            {channels.map((channel) => <option key={channel.id} value={channel.id}>{channel.name}</option>)}
          </select>
        </label>
        <label>Role<select required disabled={savingOverride} value={overrideRoleId} onChange={(event) => { setOverrideRoleId(event.target.value); resetOverride() }}><option value="">Choose role</option>{roleOptions}</select></label>
        <p>Channel allows add permissions to the member's role permissions; channel denies take precedence over allows across all their roles. Overrides affect channel permission checks; they do not grant community management permissions. Other channel and membership rules still apply.</p>
        <p>Saved overrides load when you choose a channel and role. Inherit clears that permission from this override.</p>
        {overrideError && <p role="alert">{overrideError} <button type="button" onClick={() => { setOverrideReady(false); setReloadOverride((v) => v + 1) }}>Reload override</button></p>}
        <fieldset className="override-permissions" disabled={savingOverride || !overrideReady || loadedOverrideKey !== `${overrideChannelId}:${overrideRoleId}`}><legend>Override permissions</legend>{ROLE_PERMISSIONS.map(([label, bit]) => <label key={bit}>{label}<select value={(overrideDeny & bit) ? 'deny' : (overrideAllow & bit) ? 'allow' : 'inherit'} onChange={(event) => { const choice = event.target.value; setOverrideAllow((current) => choice === 'allow' ? current | bit : current & ~bit); setOverrideDeny((current) => choice === 'deny' ? current | bit : current & ~bit) }}><option value="inherit">Inherit</option><option value="allow">Allow</option><option value="deny">Deny</option></select></label>)}</fieldset>
        <button className="outline-button" disabled={savingOverride || !overrideRoleId || !overrideChannelId || !overrideReady || loadedOverrideKey !== `${overrideChannelId}:${overrideRoleId}`}>Save override</button>
      </form>
    </section>
  )
}
