import type { useVoiceControls } from './useVoiceControls'

type Controls = ReturnType<typeof useVoiceControls>

function DeviceSelect({ label, devices, value, onChange }: { label: string; devices: MediaDeviceInfo[]; value: string; onChange: (id: string) => void }) {
  if (devices.length === 0) return null
  return <label className="voice-device">{label}
    <select value={value} onChange={(event) => onChange(event.target.value)}>
      {devices.map((device, index) => <option key={device.deviceId || index} value={device.deviceId}>{device.label || `${label} ${index + 1}`}</option>)}
    </select>
  </label>
}

export function VoiceDevices({ controls, volume, onVolume }: { controls: Controls; volume: number; onVolume: (value: number) => void }) {
  return <>
    <DeviceSelect label="Microphone" devices={controls.inputs} value={controls.activeInput} onChange={(id) => void controls.chooseInput(id)} />
    <DeviceSelect label="Speaker" devices={controls.outputs} value={controls.activeOutput} onChange={(id) => void controls.chooseOutput(id)} />
    <label className="voice-device">Speaker volume
      <input aria-label="Speaker volume" type="range" min="0" max="1" step="0.05" value={volume} onChange={(event) => onVolume(Number(event.target.value))} />
    </label>
  </>
}

function isActivationKey(key: string) { return key === ' ' || key === 'Enter' }

type ButtonsProps = { controls: Controls; canUseCamera: boolean; canShareScreen: boolean; videoFull: boolean; onLeave: () => void }

export function VoiceButtons({ controls, canUseCamera, canShareScreen, videoFull, onLeave }: ButtonsProps) {
  // Turning video off stays possible in a full room.
  const blocked = (on: boolean) => ({ disabled: videoFull && !on, 'aria-describedby': videoFull && !on ? 'voice-video-full' : undefined })
  const talk = (pressed: boolean) => void controls.setMicrophone(pressed)
  return (
    <div className="voice-controls">
      <button className="outline-button" onClick={() => talk(controls.muted)}>{controls.muted ? 'Unmute microphone' : 'Mute microphone'}</button>
      {canUseCamera && <button className="outline-button" {...blocked(controls.cameraOn)} onClick={() => void controls.toggleCamera()}>{controls.cameraOn ? 'Turn off camera' : 'Turn on camera'}</button>}
      {canShareScreen && <button className="outline-button" {...blocked(controls.sharing)} onClick={() => void controls.toggleScreenShare()}>{controls.sharing ? 'Stop sharing screen' : 'Share screen'}</button>}
      <button className="outline-button" onPointerDown={(event) => { event.preventDefault(); talk(true) }} onPointerUp={() => talk(false)} onPointerLeave={() => talk(false)} onKeyDown={(event) => { if (isActivationKey(event.key)) { event.preventDefault(); talk(true) } }} onKeyUp={(event) => { if (isActivationKey(event.key)) talk(false) }}>Hold to talk</button>
      <button className="voice-leave-button" onClick={onLeave}>Leave voice</button>
    </div>
  )
}
