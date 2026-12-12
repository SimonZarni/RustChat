import type { AuditEvent } from '../../types'

const LABELS: Record<string, (event: AuditEvent) => string> = {
  'user.suspended': (event) => `${event.actor?.username ?? 'An administrator'} suspended ${event.target?.username ?? 'an account'}`,
  'user.unsuspended': (event) => `${event.actor?.username ?? 'An administrator'} restored ${event.target?.username ?? 'an account'}`,
  'spam.settings_updated': (event) => `${event.actor?.username ?? 'Someone'} updated spam controls`,
  'spam.message_blocked': (event) => { const count = typeof event.details.count === 'number' && event.details.count > 1 ? event.details.count : 1; return `${count === 1 ? 'A message' : `${count} messages`} from ${event.actor?.username ?? 'a member'} ${count === 1 ? 'was' : 'were'} blocked: ${typeof event.details.reason === 'string' ? event.details.reason : 'spam controls'}` },
  'spam.webhook_blocked': (event) => `${typeof event.details.count === 'number' ? event.details.count : 1} webhook message attempts blocked: ${typeof event.details.reason === 'string' ? event.details.reason : 'spam controls'}`,
  'join.settings_updated': () => 'Join protection settings updated',
  'join.paused': (event) => `New joins paused after reaching ${event.details.join_limit} joins per minute`,
  'settings.updated': (event) => `${event.actor?.username ?? 'Someone'} updated the community settings`,
  'ownership.transferred': (event) => `${event.actor?.username ?? 'Someone'} transferred ownership`,
  'community.deleted': (event) => `${event.actor?.username ?? 'Someone'} deleted the community`,
  'escalation.settings_updated': (event) => `${event.actor?.username ?? 'Someone'} updated timeout suggestions`,
  'escalation.dismissed': (event) => `${event.actor?.username ?? 'Someone'} dismissed a timeout suggestion`,
  'member.note_added': (event) => `${event.actor?.username ?? 'Someone'} added a moderator note`,
  'member.note_deleted': (event) => `${event.actor?.username ?? 'Someone'} deleted a moderator note`,
  'member.removed': (event) => `${event.actor?.username ?? 'Someone'} removed a member`,
  'invite.created': (event) => `${event.actor?.username ?? 'Someone'} created an invitation`,
  'invite.revoked': (event) => `${event.actor?.username ?? 'Someone'} revoked an invitation`,
  'voice.video_restricted': (event) => `${event.actor?.username ?? 'Someone'} turned off a member's video in a voice channel`,
  'voice.video_restored': (event) => `${event.actor?.username ?? 'Someone'} allowed a member's video in a voice channel again`,
}

/** A readable sentence for an audit event; unknown event types show their raw name. */
export function describeAuditEvent(event: AuditEvent): string {
  return LABELS[event.event_type]?.(event) ?? event.event_type
}
