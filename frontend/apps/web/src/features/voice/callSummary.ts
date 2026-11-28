import type { VoiceHistoryItem } from './useVoiceHistory'

/** "45s", "4m 12s" or "1h 2m"; null when the length is not known. */
export function formatCallDuration(seconds: number | null | undefined): string | null {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0) return null
  const total = Math.floor(seconds)
  if (total < 60) return `${total}s`
  const minutes = Math.floor(total / 60)
  if (minutes < 60) return `${minutes}m ${total % 60}s`
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`
}

/**
 * Group outcome such as "2 joined · 1 declined · 1 didn't answer". Direct
 * calls have a single recipient and are already described by their status.
 */
export function groupOutcomeSummary(call: VoiceHistoryItem): string | null {
  const outcome = call.outcome
  if (!outcome || outcome.recipients < 2) return null
  const parts: string[] = []
  if (outcome.accepted.length > 0) parts.push(`${outcome.accepted.length} accepted`)
  if (outcome.declined > 0) parts.push(`${outcome.declined} declined`)
  if (outcome.no_answer > 0) parts.push(`${outcome.no_answer} didn't answer`)
  return parts.length > 0 ? parts.join(' · ') : null
}
