import { Dialog } from '../../components/Dialog'
import { useEffect, useRef, useState } from 'react'
import type { VoiceInvitation } from './useVoiceCalls'

export function IncomingCallDialog({ call, onAccept, onDecline, onExpire }: { call: VoiceInvitation; onAccept: () => Promise<void>; onDecline: () => Promise<void>; onExpire?: () => void }) {
  const [busy, setBusy] = useState(false)
  const [ringing, setRinging] = useState(true)
  const busyRef = useRef(false)
  const expireRef = useRef(onExpire)
  useEffect(() => { expireRef.current = onExpire }, [onExpire])
  useEffect(() => {
    const delay = Math.min(45_000, Math.max(0, new Date(call.expires_at).getTime() - Date.now()))
    const timer = window.setTimeout(() => { setRinging(false); expireRef.current?.() }, delay + 100)
    return () => window.clearTimeout(timer)
  }, [call.id, call.expires_at])
  async function respond(action: () => Promise<void>) {
    if (busyRef.current) return
    busyRef.current = true
    setBusy(true)
    try { await action() } finally { busyRef.current = false; setBusy(false) }
  }
  useEffect(() => {
    if (!ringing) return
    let context: AudioContext | null = null
    try {
      context = new AudioContext()
      const play = () => {
        if (!context || context.state !== 'running') return
        const oscillator = context.createOscillator()
        const gain = context.createGain()
        oscillator.frequency.value = 440
        gain.gain.value = 0.04
        oscillator.connect(gain).connect(context.destination)
        oscillator.start(); oscillator.stop(context.currentTime + 0.25)
      }
      void context.resume().then(play).catch(() => {})
      const timer = window.setInterval(play, 1800)
      return () => { window.clearInterval(timer); void context?.close() }
    } catch { return () => { void context?.close() } }
  }, [call.id, ringing])
  return <Dialog titleId="incoming-call-title" closeLabel="Decline call" onClose={() => void respond(onDecline)}>
    <p className="eyebrow" role="status">INCOMING VOICE CALL</p>
    <h2 id="incoming-call-title">{call.caller_username} is calling</h2>
    {!ringing && <p role="status">Checking whether the call is still available…</p>}
    <p>Join with your microphone muted.</p>
    <div className="dialog-actions"><button className="outline-button" disabled={busy} onClick={() => void respond(onDecline)}>Decline</button><button className="primary-button" disabled={busy} onClick={() => void respond(onAccept)}>Accept call</button></div>
  </Dialog>
}
