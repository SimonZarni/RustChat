import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useState } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Dialog } from './Dialog'

afterEach(cleanup)

function Harness({ onClose }: { onClose?: () => void }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <button onClick={() => setOpen(true)}>Open</button>
      {open && (
        <Dialog titleId="t" onClose={() => { setOpen(false); onClose?.() }} closeOnBackdrop>
          <h2 id="t">Title</h2>
          <input aria-label="First" autoFocus />
          <button>Last</button>
        </Dialog>
      )}
    </>
  )
}

describe('Dialog', () => {
  it('focuses its first field, traps Tab and returns focus to the opener on Escape', () => {
    const onClose = vi.fn()
    render(<Harness onClose={onClose} />)
    const opener = screen.getByRole('button', { name: 'Open' })
    opener.focus()
    fireEvent.click(opener)

    expect(screen.getByRole('dialog', { name: 'Title' })).toBeInTheDocument()
    expect(screen.getByLabelText('First')).toHaveFocus()

    screen.getByRole('button', { name: 'Last' }).focus()
    fireEvent.keyDown(document.activeElement!, { key: 'Tab' })
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus()
    fireEvent.keyDown(document.activeElement!, { key: 'Tab', shiftKey: true })
    expect(screen.getByRole('button', { name: 'Last' })).toHaveFocus()

    fireEvent.keyDown(window, { key: 'Escape' })
    expect(onClose).toHaveBeenCalledTimes(1)
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(opener).toHaveFocus()
  })

  it('closes when the backdrop is pressed but not when the dialog itself is', () => {
    render(<Harness />)
    fireEvent.click(screen.getByRole('button', { name: 'Open' }))
    fireEvent.mouseDown(screen.getByRole('dialog'))
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    fireEvent.mouseDown(screen.getByRole('dialog').parentElement!)
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('routes focus trapping and Escape only to the topmost dialog', () => {
    function Nested() {
      const [outer, setOuter] = useState(true)
      const [inner, setInner] = useState(false)
      return <>{outer && <Dialog titleId="outer-title" onClose={() => setOuter(false)}><h2 id="outer-title">Outer</h2><button onClick={() => setInner(true)}>Open incoming call</button></Dialog>}{inner && <Dialog titleId="inner-title" onClose={() => setInner(false)}><h2 id="inner-title">Incoming call</h2><button>Accept</button></Dialog>}</>
    }
    render(<Nested />)
    const opener = screen.getByRole('button', { name: 'Open incoming call' })
    opener.focus(); fireEvent.click(opener)
    const inner = screen.getByRole('dialog', { name: 'Incoming call' })
    expect(inner.contains(document.activeElement)).toBe(true)
    fireEvent.keyDown(window, { key: 'Escape' })
    expect(screen.queryByRole('dialog', { name: 'Incoming call' })).not.toBeInTheDocument()
    expect(screen.getByRole('dialog', { name: 'Outer' })).toBeInTheDocument()
    expect(opener).toHaveFocus()
  })
})
