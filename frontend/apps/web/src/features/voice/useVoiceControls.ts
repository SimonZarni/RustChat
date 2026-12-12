import { useCallback, useEffect, useState } from 'react'
import type { Room } from 'livekit-client'
import { errorMessage } from '../../lib/api'
import { cameraError, microphoneError, screenShareError } from './voiceErrors'

type Devices = { inputs: MediaDeviceInfo[]; outputs: MediaDeviceInfo[]; activeInput: string; activeOutput: string }

/** The audio devices the browser lists, or null: labels are optional and the room works without them. */
async function readDevices(room: Room | null): Promise<Devices | null> {
  if (!room) return null
  try {
    const devices = await navigator.mediaDevices.enumerateDevices()
    return {
      inputs: devices.filter((device) => device.kind === 'audioinput'),
      outputs: devices.filter((device) => device.kind === 'audiooutput'),
      activeInput: room.getActiveDevice('audioinput') ?? '',
      activeOutput: room.getActiveDevice('audiooutput') ?? '',
    }
  } catch { return null }
}

/** Browsers without screen capture, such as most phones, get no share button. */
export function screenCaptureSupported(): boolean {
  return typeof navigator.mediaDevices?.getDisplayMedia === 'function'
}

/** Microphone, camera and device choices for a connected room. */
export function useVoiceControls(room: Room | null, setError: (message: string) => void) {
  const [inputs, setInputs] = useState<MediaDeviceInfo[]>([])
  const [outputs, setOutputs] = useState<MediaDeviceInfo[]>([])
  const [activeInput, setActiveInput] = useState('')
  const [activeOutput, setActiveOutput] = useState('')
  const [muted, setMuted] = useState(true)
  const [, setCameraChanges] = useState(0)

  const applyDevices = useCallback((devices: Devices) => {
    setInputs(devices.inputs)
    setOutputs(devices.outputs)
    setActiveInput(devices.activeInput)
    setActiveOutput(devices.activeOutput)
  }, [])

  useEffect(() => {
    let alive = true
    void readDevices(room).then((devices) => { if (alive && devices) applyDevices(devices) })
    return () => { alive = false }
  }, [room, applyDevices])

  async function refreshDevices() {
    const devices = await readDevices(room)
    if (devices) applyDevices(devices)
  }

  async function setMicrophone(enabled: boolean) {
    if (!room) return
    try {
      await room.localParticipant.setMicrophoneEnabled(enabled)
      setMuted(!enabled)
      setError('')
      void refreshDevices()
    } catch (cause) { setError(microphoneError(cause)) }
  }

  async function toggleCamera() {
    if (!room) return
    try {
      const enable = !room.localParticipant.isCameraEnabled
      const publication = await room.localParticipant.setCameraEnabled(enable)
      // Turning off only mutes; unpublishing gives the room its video slot back.
      if (!enable && publication?.track) await room.localParticipant.unpublishTrack(publication.track)
      setCameraChanges((count) => count + 1)
      setError('')
    } catch (cause) { setError(cameraError(cause)) }
  }

  async function toggleScreenShare() {
    if (!room) return
    try {
      // No shared audio: the server grants video only.
      await room.localParticipant.setScreenShareEnabled(!room.localParticipant.isScreenShareEnabled, { audio: false })
      setCameraChanges((count) => count + 1)
      setError('')
    } catch (cause) { setError(screenShareError(cause)) }
  }

  async function chooseInput(deviceId: string) {
    if (!room) return
    try {
      await room.switchActiveDevice('audioinput', deviceId)
      setActiveInput(deviceId)
      setError('')
    } catch (cause) { setError(microphoneError(cause)) }
  }

  async function chooseOutput(deviceId: string) {
    if (!room) return
    try {
      await room.switchActiveDevice('audiooutput', deviceId)
      setActiveOutput(deviceId)
    } catch (cause) { setError(errorMessage(cause, 'Could not select speaker')) }
  }

  return { inputs, outputs, activeInput, activeOutput, muted, cameraOn: room?.localParticipant.isCameraEnabled ?? false, sharing: room?.localParticipant.isScreenShareEnabled ?? false, setMicrophone, toggleCamera, toggleScreenShare, chooseInput, chooseOutput }
}
