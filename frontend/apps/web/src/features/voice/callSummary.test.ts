import { describe, expect, it } from 'vitest'
import { formatCallDuration, groupOutcomeSummary } from './callSummary'
import type { VoiceHistoryItem } from './useVoiceHistory'

const base: VoiceHistoryItem = { id: 'c', caller_id: 'a', caller_username: 'alice', status: 'answered', created_at: '2026-11-28T00:00:00Z' }

describe('formatCallDuration', () => {
  it('formats seconds, minutes and hours', () => {
    expect(formatCallDuration(0)).toBe('0s')
    expect(formatCallDuration(45)).toBe('45s')
    expect(formatCallDuration(252)).toBe('4m 12s')
    expect(formatCallDuration(3_720)).toBe('1h 2m')
  })
  it('returns nothing when the duration is unknown or invalid', () => {
    expect(formatCallDuration(null)).toBeNull()
    expect(formatCallDuration(undefined)).toBeNull()
    expect(formatCallDuration(-1)).toBeNull()
    expect(formatCallDuration(Number.NaN)).toBeNull()
  })
})

describe('groupOutcomeSummary', () => {
  it('summarises group calls', () => {
    const call = { ...base, outcome: { recipients: 4, accepted: [{ user_id: 'u1', username: 'bo' }, { user_id: 'u2', username: 'cy' }], declined: 1, no_answer: 1 } }
    expect(groupOutcomeSummary(call)).toBe('2 accepted · 1 declined · 1 didn\'t answer')
  })
  it('stays silent for direct calls and for servers that send no outcome', () => {
    expect(groupOutcomeSummary(base)).toBeNull()
    expect(groupOutcomeSummary({ ...base, outcome: { recipients: 1, accepted: [], declined: 1, no_answer: 0 } })).toBeNull()
  })
})
