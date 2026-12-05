import { expect, test, type BrowserContext } from '@playwright/test'

test('syncs across tabs and requires a choice for conflicting edits', async ({ browser }) => {
  let content = '', revision = 0
  const now = '2026-12-05T00:00:00Z'
  const conversation = { id: 'conversation', kind: 'direct', created_by: 'me', created_at: now, members: ['me', 'peer'] }
  const configure = async (context: BrowserContext) => {
    await context.route('**/api/v1/**', async (route) => {
      const url = new URL(route.request().url()), path = url.pathname, method = route.request().method()
      if (path.endsWith('/draft')) {
        if (method === 'PUT') {
          const body = route.request().postDataJSON() as { content: string; revision: number }
          if (body.revision !== revision) return route.fulfill({ status: 409, json: { error: { code: 'DRAFT_CONFLICT', message: 'Conflict' } } })
          content = body.content; revision++
        }
        return route.fulfill({ json: { content, revision } })
      }
      const bodies: Record<string, unknown> = {
        '/api/v1/auth/me': { user: { id: 'me', username: 'me', created_at: now } },
        '/api/v1/conversations': { conversations: [conversation] },
        '/api/v1/communities': { communities: [] },
        '/api/v1/notifications': { notifications: [], unread_count: 0 },
        '/api/v1/voice-calls': { calls: [] },
        '/api/v1/conversations/conversation/messages': { messages: [], next_before: null },
        '/api/v1/conversations/conversation/members': { members: [{ id: 'me', username: 'me', created_at: now }, { id: 'peer', username: 'peer', created_at: now }] },
        '/api/v1/conversations/conversation/read-cursors': { cursors: [] },
        '/api/v1/conversations/conversation/delivery-cursors': { cursors: [] },
        '/api/v1/conversations/conversation/pins': { messages: [] },
        '/api/v1/conversations/conversation/voice-calls': { calls: [], next_cursor: null },
      }
      await route.fulfill({ json: bodies[path] ?? {} })
    })
  }
  const firstContext = await browser.newContext(), secondContext = await browser.newContext()
  await configure(firstContext); await configure(secondContext)
  const first = await firstContext.newPage(), second = await secondContext.newPage()
  await first.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await second.routeWebSocket(/\/api\/v1\/realtime/, (socket) => { socket.onMessage(() => {}) })
  await first.goto('/')
  await first.getByLabel('Write a message').fill('draft from first')
  await expect.poll(() => content).toBe('draft from first')
  await second.goto('/')
  await expect(second.getByLabel('Write a message')).toHaveValue('draft from first')
  await second.getByLabel('Write a message').fill('second device edit')
  await expect.poll(() => content).toBe('second device edit')
  await first.getByLabel('Write a message').fill('first device edit')
  await expect(first.getByRole('group', { name: 'Draft conflict' })).toBeVisible()
  await expect(first.getByLabel('Write a message')).toHaveValue('first device edit')
  await first.getByRole('button', { name: 'Keep my draft' }).click()
  await expect.poll(() => content).toBe('first device edit')
  await firstContext.close(); await secondContext.close()
})
