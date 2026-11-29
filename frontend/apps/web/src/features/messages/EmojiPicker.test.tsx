import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MessageComposer } from './MessageComposer'

beforeEach(() => localStorage.clear())
afterEach(cleanup)

function setup(readOnly = false) {
  render(<MessageComposer userId="me" conversationId="dm-1" placeholder="Message" readOnly={readOnly} replyTo={null} replyAuthor="" onCancelReply={vi.fn()} onSend={vi.fn().mockResolvedValue(undefined)} onTyping={vi.fn()} />)
  return screen.getByLabelText('Write a message') as HTMLTextAreaElement
}
const openPicker = () => fireEvent.click(screen.getByRole('button', { name: 'Add emoji' }))

describe('emoji picker', () => {
  it('opens a named dialog with the search field focused', () => {
    setup()
    expect(screen.getByRole('button', { name: 'Add emoji' })).toHaveAttribute('aria-expanded', 'false')
    openPicker()
    const picker = screen.getByRole('dialog', { name: 'Emoji picker' })
    expect(screen.getByRole('button', { name: 'Add emoji' })).toHaveAttribute('aria-expanded', 'true')
    expect(within(picker).getByLabelText('Search emoji')).toHaveFocus()
    expect(within(picker).getByRole('group', { name: 'Smileys' })).toBeInTheDocument()
    expect(within(picker).getByRole('button', { name: 'grinning face' })).toBeInTheDocument()
  })

  it('inserts at the caret, closes, and returns focus to the message with the caret after it', () => {
    const box = setup()
    fireEvent.change(box, { target: { value: 'hello world' } })
    box.setSelectionRange(5, 5)
    openPicker()
    fireEvent.click(screen.getByRole('button', { name: 'thumbs up' }))
    expect(box.value).toBe('hello👍 world')
    expect(screen.queryByRole('dialog', { name: 'Emoji picker' })).not.toBeInTheDocument()
    expect(box).toHaveFocus()
    expect(box.selectionStart).toBe(7)
    expect(localStorage.getItem('rustchat:draft:me:dm-1')).toBe('hello👍 world')
  })

  it('replaces selected text', () => {
    const box = setup()
    fireEvent.change(box, { target: { value: 'say cheese' } })
    box.setSelectionRange(4, 10)
    openPicker()
    fireEvent.click(screen.getByRole('button', { name: 'party popper' }))
    expect(box.value).toBe('say 🎉')
  })

  it('searches by name and picks the first result with Enter', () => {
    const box = setup()
    openPicker()
    const search = screen.getByLabelText('Search emoji')
    fireEvent.change(search, { target: { value: 'heart' } })
    const group = screen.getByRole('group', { name: 'Results' })
    expect(within(group).getAllByRole('button').length).toBeGreaterThan(3)
    const first = within(group).getAllByRole('button')[0]!.textContent
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(box.value).toBe(first)
  })

  it('says so when nothing matches', () => {
    setup()
    openPicker()
    fireEvent.change(screen.getByLabelText('Search emoji'), { target: { value: 'zzzzzz' } })
    expect(within(screen.getByRole('dialog', { name: 'Emoji picker' })).getByRole('status')).toHaveTextContent('No emoji found.')
  })

  it('is one tab stop in the grid, navigated with the arrow keys', () => {
    setup()
    openPicker()
    const picker = screen.getByRole('dialog', { name: 'Emoji picker' })
    const emojiButtons = within(picker).getAllByRole('button')
    expect(emojiButtons.filter((button) => button.tabIndex === 0)).toHaveLength(1)
    fireEvent.keyDown(screen.getByLabelText('Search emoji'), { key: 'ArrowDown' })
    const first = emojiButtons[0]!
    expect(first).toHaveFocus()
    fireEvent.keyDown(first, { key: 'ArrowRight' })
    expect(emojiButtons[1]).toHaveFocus()
    fireEvent.keyDown(emojiButtons[1]!, { key: 'ArrowDown' })
    expect(emojiButtons[9]).toHaveFocus()
    fireEvent.keyDown(emojiButtons[9]!, { key: 'ArrowUp' })
    expect(emojiButtons[1]).toHaveFocus()
    fireEvent.keyDown(emojiButtons[1]!, { key: 'End' })
    expect(emojiButtons.at(-1)).toHaveFocus()
    fireEvent.keyDown(emojiButtons.at(-1)!, { key: 'Home' })
    expect(first).toHaveFocus()
    fireEvent.keyDown(first, { key: 'ArrowLeft' })
    expect(first).toHaveFocus()
  })

  it('closes with Escape and gives focus back to its button', () => {
    setup()
    openPicker()
    fireEvent.keyDown(screen.getByLabelText('Search emoji'), { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Emoji picker' })).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Add emoji' })).toHaveFocus()
  })

  it('closes when the pointer goes elsewhere', () => {
    setup()
    openPicker()
    fireEvent.pointerDown(document.body)
    expect(screen.queryByRole('dialog', { name: 'Emoji picker' })).not.toBeInTheDocument()
  })

  it('lists recently used emoji first the next time it opens', () => {
    setup()
    openPicker()
    fireEvent.click(screen.getByRole('button', { name: 'fire' }))
    openPicker()
    const recent = screen.getByRole('group', { name: 'Recent' })
    expect(within(recent).getByRole('button', { name: 'fire' })).toBeInTheDocument()
  })

  it('is unavailable in a read-only conversation', () => {
    setup(true)
    expect(screen.getByRole('button', { name: 'Add emoji' })).toBeDisabled()
  })

  it('refuses an emoji that would exceed the message length limit', () => {
    const box = setup()
    fireEvent.change(box, { target: { value: 'a'.repeat(3999) } })
    openPicker()
    fireEvent.click(screen.getByRole('button', { name: 'fire' }))
    expect(box.value).toHaveLength(3999)
  })
})
