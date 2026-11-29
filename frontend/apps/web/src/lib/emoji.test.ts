import { beforeEach, describe, expect, it } from 'vitest'
import { ALL_EMOJI, EMOJI_GROUPS, readRecentEmoji, rememberEmoji, searchEmoji } from './emoji'

beforeEach(() => localStorage.clear())

describe('emoji data', () => {
  it('has named, unique emoji in every group', () => {
    expect(EMOJI_GROUPS.length).toBeGreaterThan(4)
    for (const group of EMOJI_GROUPS) expect(group.items.length).toBeGreaterThan(5)
    for (const entry of ALL_EMOJI) { expect(entry.emoji.length).toBeGreaterThan(0); expect(entry.name.trim().length).toBeGreaterThan(2) }
    expect(new Set(ALL_EMOJI.map((entry) => entry.emoji)).size).toBe(ALL_EMOJI.length)
  })
})

describe('searchEmoji', () => {
  it('matches every typed word anywhere in the name, ignoring case', () => {
    expect(searchEmoji('HEART').map((entry) => entry.emoji)).toContain('❤️')
    expect(searchEmoji('face tears').map((entry) => entry.name)).toEqual(['face with tears of joy'])
  })
  it('returns nothing for blank or unknown queries', () => {
    expect(searchEmoji('   ')).toEqual([])
    expect(searchEmoji('zzzzzz')).toEqual([])
  })
})

describe('recent emoji', () => {
  it('remembers picks newest first without repeats and caps the list', () => {
    for (const emoji of ['😀', '😂', '❤️', '😀']) rememberEmoji(emoji)
    expect(readRecentEmoji().map((entry) => entry.emoji)).toEqual(['😀', '❤️', '😂'])
    for (const entry of ALL_EMOJI.slice(0, 20)) rememberEmoji(entry.emoji)
    expect(readRecentEmoji()).toHaveLength(8)
  })
  it('ignores damaged or unknown stored data', () => {
    localStorage.setItem('rustchat:recent-emoji', '{not json')
    expect(readRecentEmoji()).toEqual([])
    localStorage.setItem('rustchat:recent-emoji', JSON.stringify(['not-an-emoji', 42, '😀']))
    expect(readRecentEmoji().map((entry) => entry.emoji)).toEqual(['😀'])
  })
})
