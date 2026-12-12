export type MediaSourceName = 'microphone' | 'camera' | 'screen_share'
export type VoiceToken = { url: string; token: string; expires_at: number; sources?: string[]; video_limit?: number }
export type VoiceTarget = { title: string; tokenPath: string; channelId?: string; autoJoin?: boolean; callId?: string }
