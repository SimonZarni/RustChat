import { useEffect, useRef, useState } from 'react'

/** Which of the shell's dialogs and pages are open, plus the shortcuts that open them. */
export function useDialogs() {
  const [showNewConversation, setShowNewConversation] = useState(false)
  const [showPeople, setShowPeople] = useState(false)
  const [showNotifications, setShowNotifications] = useState(false)
  const [showSettings, setShowSettings] = useState(false)
  const [showSearch, setShowSearch] = useState(false)
  const [showThreads, setShowThreads] = useState(false)
  const settingsButtonRef = useRef<HTMLButtonElement | null>(null)
  const settingsWasOpen = useRef(false)
  // Return focus to the Settings button once the page has closed and the sidebar is interactive again.
  useEffect(() => {
    if (settingsWasOpen.current && !showSettings) settingsButtonRef.current?.focus()
    settingsWasOpen.current = showSettings
  }, [showSettings])

  return {
    showNewConversation, setShowNewConversation, showPeople, setShowPeople, showNotifications, setShowNotifications,
    showSettings, setShowSettings, showSearch, setShowSearch, showThreads, setShowThreads, settingsButtonRef,
  }
}

export type Dialogs = ReturnType<typeof useDialogs>

/** Ctrl/⌘ + K opens the new-conversation dialog unless the user is typing; Ctrl/⌘ + Shift + F opens search. */
export function useShortcuts({ setShowNewConversation, setShowSearch }: Dialogs) {
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      const target = event.target
      const typing = target instanceof HTMLElement && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
      if (!typing && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        setShowNewConversation(true)
      }
      // Ctrl/⌘ + Shift + F opens message search, including from inside the composer.
      if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === 'f') {
        event.preventDefault()
        setShowSearch(true)
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [setShowNewConversation, setShowSearch])
}
