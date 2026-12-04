import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Message } from '../../types'
import { PinnedMessages } from './PinnedMessages'

afterEach(cleanup)

it('shows the pinned message and opens it with the keyboard', () => {
  const message = { id: 'm', sender_id: 'u', content: 'Remember this', created_at: '2026-11-30T00:00:00Z' } as Message
  const open = vi.fn()
  render(<PinnedMessages messages={[message]} profiles={{ u: { id: 'u', username: 'Alice', created_at: message.created_at } }} onClose={vi.fn()} onOpen={open} />)
  expect(screen.getByRole('heading', { name: 'Pinned messages' })).toHaveFocus()
  fireEvent.click(screen.getByRole('button', { name: /Remember this/ }))
  expect(open).toHaveBeenCalledWith(message)
})

it('shows an empty state and closes on Escape', () => {
  const close = vi.fn()
  render(<PinnedMessages messages={[]} profiles={{}} onClose={close} onOpen={vi.fn()} />)
  expect(screen.getByText('No pinned messages yet.')).toBeInTheDocument()
  fireEvent.keyDown(window, { key: 'Escape' })
  expect(close).toHaveBeenCalledOnce()
})
