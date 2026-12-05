import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { User } from '../../types'
import { MessageComposer } from './MessageComposer'

beforeEach(() => {
  localStorage.clear(); sessionStorage.clear()
  let content = '', revision = 0
  vi.stubGlobal('fetch', vi.fn(async (_path: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === 'PUT') { content = JSON.parse(String(init.body)).content; revision++ }
    return new Response(JSON.stringify({ content, revision }))
  }))
})
afterEach(() => { cleanup(); vi.unstubAllGlobals() })

const person = (username: string): User => ({ id: `id-${username}`, username, created_at: '2026-01-01T00:00:00Z' })
const members = ['alice', 'albert', 'malik', 'bob'].map(person)

function setup(onSend = vi.fn().mockResolvedValue(undefined)) {
  render(<MessageComposer userId="me" conversationId="dm-1" placeholder="Message" readOnly={false} replyTo={null} replyAuthor="" members={members} onCancelReply={vi.fn()} onSend={onSend} onTyping={vi.fn()} />)
  return { onSend, box: screen.getByLabelText('Write a message') as HTMLTextAreaElement }
}
const type = (box: HTMLTextAreaElement, text: string) => fireEvent.change(box, { target: { value: text } })

describe('mention suggestions', () => {
  it('suggest members for the name being typed, prefix matches first', () => {
    const { box } = setup()
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    type(box, 'hello @al')
    const options = within(screen.getByRole('listbox', { name: 'Mention a member' })).getAllByRole('option')
    expect(options.map((option) => option.textContent)).toEqual(['A@albert', 'A@alice', 'M@malik'])
    expect(options[0]).toHaveAttribute('aria-selected', 'true')
    expect(box).toHaveAttribute('aria-activedescendant', options[0]!.id)
    expect(screen.getByRole('status')).toHaveTextContent('3 members to mention')
  })

  it('stay out of the way for ordinary text, email addresses and unknown names', () => {
    const { box } = setup()
    type(box, 'write to bob@al')
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    type(box, 'hi @zzz')
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(box).not.toHaveAttribute('aria-activedescendant')
  })

  it('choose the highlighted member with the arrow keys and Enter, without sending the message', () => {
    const { box, onSend } = setup()
    type(box, 'hi @al')
    fireEvent.keyDown(box, { key: 'ArrowDown' })
    expect(screen.getAllByRole('option')[1]).toHaveAttribute('aria-selected', 'true')
    fireEvent.keyDown(box, { key: 'Enter' })
    expect(box.value).toBe('hi @alice ')
    expect(box.selectionStart).toBe(10)
    expect(onSend).not.toHaveBeenCalled()
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(localStorage.getItem('rustchat:draft:me:dm-1')).toBe('hi @alice ')
  })

  it('wrap around with ArrowUp and also accept Tab', () => {
    const { box } = setup()
    type(box, '@al')
    fireEvent.keyDown(box, { key: 'ArrowUp' })
    expect(screen.getAllByRole('option')[2]).toHaveAttribute('aria-selected', 'true')
    fireEvent.keyDown(box, { key: 'Tab' })
    expect(box.value).toBe('@malik ')
  })

  it('can be chosen with the pointer', () => {
    const { box } = setup()
    type(box, '@bo')
    fireEvent.mouseDown(screen.getByRole('option', { name: /bob/ }))
    expect(box.value).toBe('@bob ')
  })

  it('are dismissed with Escape, after which Enter sends as usual', () => {
    const { box, onSend } = setup()
    type(box, 'ask @al')
    fireEvent.keyDown(box, { key: 'Escape' })
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    fireEvent.keyDown(box, { key: 'Enter' })
    return vi.waitFor(() => expect(onSend).toHaveBeenCalledWith('ask @al', [], expect.objectContaining({ content: 'ask @al' }), expect.any(String)))
  })

  it('come back when the name being typed changes after a dismissal', () => {
    const { box } = setup()
    type(box, 'ask @al')
    fireEvent.keyDown(box, { key: 'Escape' })
    type(box, 'ask @ali')
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    type(box, 'ask @ali and @bo')
    expect(screen.getByRole('listbox')).toBeInTheDocument()
  })

  it('send a normal message with Enter when nothing is being suggested', () => {
    const { box, onSend } = setup()
    type(box, 'plain message')
    fireEvent.keyDown(box, { key: 'Enter' })
    return vi.waitFor(() => expect(onSend).toHaveBeenCalledWith('plain message', [], expect.objectContaining({ content: 'plain message' }), expect.any(String)))
  })
})
