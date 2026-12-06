import { render, screen } from '@testing-library/react'
import { expect, it, vi } from 'vitest'
import { NotificationDialog } from './NotificationDialog'
it('identifies a webhook mention without presenting it as a user', () => {
 render(<NotificationDialog items={[{id:'n',kind:'mention',actor_id:null,actor_username:null,actor_webhook_name:'Build bot',conversation_id:'c',message_id:'m',community_id:'g',thread_root_id:null,event_type:null,created_at:'2026-01-01T00:00:00Z',read_at:null}]} unreadCount={1} onClose={vi.fn()} onRead={vi.fn(async()=>{})} onReadAll={vi.fn(async()=>{})} onRefresh={vi.fn(async()=>{})} onOpenConversation={vi.fn()} onOpenFriends={vi.fn()} onOpenCommunity={vi.fn()} />)
 expect(screen.getByRole('button',{name:/Build bot \(webhook\) mentioned you/})).toBeInTheDocument()
})
