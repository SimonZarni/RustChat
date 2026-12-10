import { useCallback, useEffect, useRef, useState } from 'react'
import { api, ApiRequestError } from '../../lib/api'
import { uuid7 } from '../../lib/ids'

type Draft = { content: string; revision: number; reply_to_message_id?: string | null; reply_to_preview?: string | null; operation_id?: string | null }
type Pending = Draft & { operation_id: string }
type LocalDraft = { content: string; revision: number | null; dirty: boolean; pending: Pending | null; reply_to_message_id?: string | null; lastSendId?: string; sendAttempt?: { key: string; id: string } }
type Conflict = Draft
type Recovery = { key: string; content: string; reply_to_message_id?: string | null; sendAttempt?: { key: string; id: string } }
const sameDraft = (a: Pick<Draft, 'content' | 'reply_to_message_id'>, b: Pick<Draft, 'content' | 'reply_to_message_id'>) => a.content === b.content && (a.reply_to_message_id ?? null) === (b.reply_to_message_id ?? null)
const runtimeId = crypto.randomUUID()

const get = (key: string) => { try { return localStorage.getItem(key) } catch { return null } }
const put = (key: string, value: string) => { try { localStorage.setItem(key, value); return true } catch { return false } }
const remove = (key: string) => { try { localStorage.removeItem(key) } catch { /* Storage can be disabled. */ } }
function findRecoveries(legacyKey: string, ownKey: string): Recovery[] {
  try {
    const found: Recovery[] = []
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i)
      if (!key?.startsWith(`${legacyKey}:local:`) || key === ownKey) continue
      const value = localStorage.getItem(key)
      if (!value) continue
      if (key.includes(':recovery:')) {
        try {
          const saved = JSON.parse(value) as { content?: unknown; reply_to_message_id?: string | null; sendAttempt?: Recovery['sendAttempt'] }
          if (typeof saved.content === 'string') found.push({ key, content: saved.content, reply_to_message_id: saved.reply_to_message_id, sendAttempt: saved.sendAttempt })
          else found.push({ key, content: value })
        } catch { found.push({ key, content: value }) }
      }
      else {
        try { const record = JSON.parse(value) as LocalDraft; if ((record.dirty || record.sendAttempt) && typeof record.content === 'string') found.push({ key, content: record.content, reply_to_message_id: record.reply_to_message_id, sendAttempt: record.sendAttempt }) } catch { /* Ignore malformed metadata. */ }
      }
    }
    return found
  } catch { return [] }
}

function tabId() {
  try {
    const old = sessionStorage.getItem('rustchat:draft-tab')
    if (old) return old
    const id = crypto.randomUUID()
    sessionStorage.setItem('rustchat:draft-tab', id)
    return id
  } catch { return crypto.randomUUID() }
}

/** Revision-checked writes never replace another device's changes without consent. */
// eslint-disable-next-line max-lines-per-function -- predates the limit
export function useSyncedDraft(userId: string, conversationId: string, rootId?: string) {
  const legacyKey = `rustchat:draft:${userId}:${conversationId}${rootId ? `:thread:${rootId}` : ''}`
  const [localKey] = useState(() => `${legacyKey}:local:${tabId()}:${runtimeId}`)
  const path = `/api/v1/conversations/${conversationId}/draft`
  const query = `?user_id=${encodeURIComponent(userId)}${rootId ? `&thread_root_id=${encodeURIComponent(rootId)}` : ''}`
  const [initial] = useState<LocalDraft>(() => {
    let stored: LocalDraft | null = null
    try {
      const activeKey = `rustchat:draft-active:${legacyKey}`
      const previousKey = sessionStorage.getItem(activeKey)
      stored = JSON.parse(get(localKey) ?? (previousKey ? get(previousKey) : null) ?? 'null') as LocalDraft | null
      sessionStorage.setItem(activeKey, localKey)
    } catch { /* Ignore corrupted or unavailable local metadata. */ }
    const legacy = get(legacyKey) ?? ''
    return stored && typeof stored.content === 'string' && (stored.revision === null || Number.isSafeInteger(stored.revision))
      ? stored : { content: legacy, revision: null, dirty: Boolean(legacy), pending: null }
  })
  const record = useRef(initial)
  const editVersion = useRef(0)
  const [draft, setDraft] = useState(initial.content)
  const [replyId, setReplyId] = useState(initial.reply_to_message_id ?? null)
  const [replyPreview, setReplyPreview] = useState<string | null>(null)
  const [conflict, setConflict] = useState<Conflict | null>(null)
  const [status, setStatus] = useState('')
  const [recoveries, setRecoveries] = useState(() => findRecoveries(legacyKey, localKey))
  const alive = useRef(false)
  const generation = useRef(0)
  const busy = useRef(false)
  const sending = useRef(false)
  const timer = useRef(0)
  const controller = useRef<AbortController | null>(null)
  const conflictRef = useRef<Conflict | null>(null)
  const unsupported = useRef(false)
  // The server refused to create this draft, so it holds nothing for a send to preserve or clear.
  const limited = useRef(false)
  const localAvailable = useRef(true)
  const saveLocal = useCallback(() => {
    localAvailable.current = put(localKey, JSON.stringify(record.current))
    if (record.current.content) put(legacyKey, record.current.content)
    else remove(legacyKey)
  }, [localKey, legacyKey])

  const sync = useCallback(async function synchronize() {
    if (!alive.current || busy.current || sending.current || conflictRef.current) return
    busy.current = true
    limited.current = false
    const run = generation.current
    const abort = new AbortController()
    controller.current = abort
    let saved = false
    try {
      let local = record.current
      if (local.pending) {
        const result = await api<Draft>(path, { method: 'PUT', signal: abort.signal, body: JSON.stringify({ user_id: userId, thread_root_id: rootId ?? null, ...local.pending }) })
        if (!alive.current || generation.current !== run) return
        if (!Number.isSafeInteger(result.revision) || typeof result.content !== 'string') throw new Error('Invalid draft response')
        local = { ...record.current, revision: result.revision, pending: null, dirty: !sameDraft(record.current, result) }
        record.current = local
        saveLocal()
      }
      const remote = await api<Draft>(`${path}${query}`, { signal: abort.signal })
      if (!alive.current || generation.current !== run) return
      if (!Number.isSafeInteger(remote.revision) || typeof remote.content !== 'string') { unsupported.current = true; throw new Error('Invalid draft response') }
      unsupported.current = false
      local = record.current
      if (local.dirty && local.lastSendId && remote.operation_id === local.lastSendId && remote.content === '' && !remote.reply_to_message_id && remote.revision === (local.revision ?? -1) + 1) {
        local = { ...local, revision: remote.revision, lastSendId: undefined }
        record.current = local
        saveLocal()
      }
      if (local.dirty && !sameDraft(local, remote) && (local.revision === null ? remote.revision !== 0 : local.revision !== remote.revision)) {
        conflictRef.current = remote
        setConflict(remote)
        setStatus('This draft also changed on another device. Choose which version to keep.')
        return
      }
      if (!local.dirty || sameDraft(local, remote)) {
        record.current = { ...local, content: remote.content, reply_to_message_id: remote.reply_to_message_id ?? null, revision: remote.revision, dirty: false, pending: null }
        setDraft(remote.content)
        setReplyId(remote.reply_to_message_id ?? null)
        setReplyPreview(remote.reply_to_preview ?? null)
        setStatus('')
        saveLocal()
        return
      }
      const pending = { content: local.content, reply_to_message_id: local.reply_to_message_id ?? null, revision: remote.revision, operation_id: crypto.randomUUID() }
      record.current = { ...local, revision: remote.revision, pending }
      saveLocal()
      const result = await api<Draft>(path, { method: 'PUT', signal: abort.signal, body: JSON.stringify({ user_id: userId, thread_root_id: rootId ?? null, ...pending }) })
      if (!alive.current || generation.current !== run) return
      if (!Number.isSafeInteger(result.revision) || typeof result.content !== 'string') throw new Error('Invalid draft response')
      record.current = { ...record.current, revision: result.revision, pending: null, dirty: !sameDraft(record.current, result) }
      saved = true
      setStatus('')
      saveLocal()
    } catch (cause) {
      if (!alive.current || generation.current !== run) return
      if (cause instanceof ApiRequestError && cause.status === 404 && record.current.revision === null) unsupported.current = true
      if (cause instanceof ApiRequestError && cause.status === 409 && cause.code === 'DRAFT_CONFLICT') {
        record.current = { ...record.current, pending: null }
        saveLocal()
        try {
          const remote = await api<Draft>(`${path}${query}`, { signal: abort.signal })
          if (!alive.current || generation.current !== run) return
          conflictRef.current = remote
          setConflict(remote)
          setStatus('This draft also changed on another device. Choose which version to keep.')
        } catch { setStatus(localAvailable.current ? 'Draft saved locally. Sync will retry.' : 'Draft could not be saved. Keep this tab open and check storage and connectivity.') }
      } else if (cause instanceof ApiRequestError && cause.code === 'DRAFT_LIMIT') {
        limited.current = true
        // Drop the rejected write: replaying it after a send would bring the sent text back as a draft.
        record.current = { ...record.current, pending: null }
        saveLocal()
        setStatus('Draft limit reached. This draft is kept on this device.')
      }
      else if (cause instanceof ApiRequestError && cause.status === 404 && record.current.reply_to_message_id) setStatus('The reply target or conversation is unavailable. Cancel the reply or check your access; your draft is kept on this device.')
      else setStatus(localAvailable.current ? 'Draft saved locally. Sync will retry.' : 'Draft could not be saved. Keep this tab open and check storage and connectivity.')
    } finally {
      busy.current = false
      if (controller.current === abort) controller.current = null
      if (alive.current && !conflictRef.current && (record.current.dirty || generation.current !== run)) {
        window.clearTimeout(timer.current)
        timer.current = window.setTimeout(() => { void synchronize() }, generation.current !== run || saved ? 0 : 5000)
      }
    }
  }, [path, query, rootId, saveLocal, userId])

  useEffect(() => {
    alive.current = true
    const epochs = generation
    epochs.current++
    void Promise.resolve().then(sync)
    const refresh = () => { setRecoveries(findRecoveries(legacyKey, localKey)); void sync() }
    const onStorage = (event: StorageEvent) => { if (event.key?.startsWith(`${legacyKey}:local:`)) setRecoveries(findRecoveries(legacyKey, localKey)) }
    const interval = window.setInterval(refresh, 15000)
    window.addEventListener('online', refresh)
    window.addEventListener('focus', refresh)
    window.addEventListener('storage', onStorage)
    return () => { alive.current = false; epochs.current++; controller.current?.abort(); window.clearTimeout(timer.current); window.clearInterval(interval); window.removeEventListener('online', refresh); window.removeEventListener('focus', refresh); window.removeEventListener('storage', onStorage) }
  }, [sync, legacyKey, localKey])

  const update = useCallback((value: string) => {
    editVersion.current++
    record.current = { ...record.current, content: value, dirty: true }
    setDraft(value)
    saveLocal()
    if (!localAvailable.current) setStatus('Browser storage is unavailable. Keep this tab open until the draft syncs.')
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => { void sync() }, 750)
  }, [saveLocal, sync])

  const updateReply = useCallback((value: string | null) => {
    if ((record.current.reply_to_message_id ?? null) === value) return
    editVersion.current++
    record.current = { ...record.current, reply_to_message_id: value, dirty: true }
    setReplyId(value)
    setReplyPreview(null)
    saveLocal()
    if (!localAvailable.current) setStatus('Browser storage is unavailable. Keep this tab open until the draft syncs.')
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => { void sync() }, 750)
  }, [saveLocal, sync])

  const resolve = useCallback((keepMine: boolean) => {
    const remote = conflictRef.current
    if (!remote) return
    if (keepMine) record.current = { ...record.current, revision: remote.revision, dirty: true, pending: null }
    else {
      // Retain the discarded local text so it remains recoverable.
      if ((record.current.content || record.current.reply_to_message_id) && !sameDraft(record.current, remote) && !put(`${localKey}:recovery:${crypto.randomUUID()}`, JSON.stringify({ content: record.current.content, reply_to_message_id: record.current.reply_to_message_id, sendAttempt: record.current.sendAttempt }))) {
        setStatus('Cannot save a recovery copy. Free browser storage before replacing this draft.')
        return
      }
      record.current = { ...record.current, content: remote.content, reply_to_message_id: remote.reply_to_message_id ?? null, revision: remote.revision, dirty: false, pending: null }
      setDraft(remote.content)
      setReplyId(remote.reply_to_message_id ?? null)
      setReplyPreview(remote.reply_to_preview ?? null)
    }
    conflictRef.current = null
    setConflict(null)
    setStatus('')
    saveLocal()
    setRecoveries(findRecoveries(legacyKey, localKey))
    void sync()
  }, [legacyKey, localKey, saveLocal, sync])

  const recover = useCallback((item: Recovery) => {
    if ((record.current.content || record.current.reply_to_message_id) && !sameDraft(record.current, item) && !put(`${localKey}:recovery:${crypto.randomUUID()}`, JSON.stringify({ content: record.current.content, reply_to_message_id: record.current.reply_to_message_id, sendAttempt: record.current.sendAttempt }))) {
      setStatus('Cannot save a recovery copy. Free browser storage before replacing this draft.')
      return
    }
    record.current = { ...record.current, sendAttempt: item.sendAttempt }
    update(item.content)
    updateReply(item.reply_to_message_id ?? null)
    // Leave the source intact until the recovered text has safely synchronized.
    setRecoveries(findRecoveries(legacyKey, localKey).filter((entry) => entry.key !== item.key))
  }, [legacyKey, localKey, update, updateReply])
  const discardRecovery = useCallback((item: Recovery) => {
    remove(item.key)
    setRecoveries(findRecoveries(legacyKey, localKey))
  }, [legacyKey, localKey])

  const prepareSend = useCallback(async (snapshot: string): Promise<{ userId: string; revision?: number; content?: string; replyToId?: string | null } | undefined> => {
    const snapshotReply = record.current.reply_to_message_id ?? null
    if (recoveries.some((item) => item.content === snapshot && item.sendAttempt && item.sendAttempt.id !== record.current.sendAttempt?.id)) {
      setStatus('A previous send may still be pending. Restore its local draft before retrying.')
      throw new Error('Previous send needs recovery')
    }
    if (!snapshot.trim() && !snapshotReply) { sending.current = true; return unsupported.current ? undefined : { userId, replyToId: null } }
    window.clearTimeout(timer.current)
    // A write already in flight must settle before its revision can be used.
    for (let attempt = 0; busy.current && attempt < 200; attempt++) await new Promise((resolve) => window.setTimeout(resolve, 50))
    if (!busy.current) await sync()
    if (record.current.content !== snapshot || (record.current.reply_to_message_id ?? null) !== snapshotReply) {
      setStatus('The draft changed while preparing to send. Review it and try again.')
      throw new Error('Draft changed')
    }
    // Refuse to send when an older server cannot preserve the draft transactionally.
    if (unsupported.current && !conflictRef.current) {
      setStatus('Draft sync is unavailable. Update the server or check your access before sending.')
      throw new Error('Draft sync unavailable')
    }
    if (limited.current && !busy.current && !conflictRef.current) {
      sending.current = true
      return { userId, replyToId: snapshotReply }
    }
    if (busy.current || conflictRef.current || record.current.dirty || record.current.revision === null || record.current.revision <= 0) {
      setStatus('Draft is not synced. Resolve any conflict or reconnect before sending.')
      throw new Error('Draft not synced')
    }
    sending.current = true
    return { userId, revision: record.current.revision, content: snapshot, replyToId: snapshotReply }
  }, [sync, userId, recoveries])

  const sendId = useCallback((key: string) => {
    const previous = record.current.sendAttempt
    if (previous?.key === key) return previous.id
    const id = uuid7()
    record.current = { ...record.current, sendAttempt: { key, id } }
    saveLocal()
    return id
  }, [saveLocal])
  const sent = useCallback((id: string) => {
    sending.current = false
    if (record.current.sendAttempt?.id !== id) return
    record.current = { ...record.current, sendAttempt: undefined, lastSendId: id }
    saveLocal()
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => { void sync() }, 0)
  }, [saveLocal, sync])
  const sendFailed = useCallback(() => {
    sending.current = false
    if (record.current.dirty) void sync()
  }, [sync])

  return { draft, replyId, replyPreview, update, updateReply, conflict, status, resolve, recoveries, recover, discardRecovery, current: record, editVersion, prepareSend, sendId, sent, sendFailed }
}
