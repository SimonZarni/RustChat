export type Subject = { id: string; username: string; status: 'member' | 'banned' | 'former' }

export const statusSuffix = (member: Subject) => member.status === 'banned' ? ' (banned)' : member.status === 'former' ? ' (former member)' : ''
