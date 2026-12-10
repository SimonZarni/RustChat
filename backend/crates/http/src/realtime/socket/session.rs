//! Presence of this user, and keeping the connection and its session honest.

use super::*;

impl Connection {
    pub(super) async fn shows_presence(&self, user: UserId) -> bool {
        self.state
            .auth
            .privacy(user)
            .await
            .is_ok_and(|privacy| privacy.presence_visible)
    }

    async fn publish_own_presence(&self, online: bool) {
        if self.shows_presence(self.user_id).await {
            self.state.publish_presence(crate::PresenceEvent {
                user_id: self.user_id.as_uuid(),
                online: Some(online),
                occurred_at: time::OffsetDateTime::now_utc(),
            });
        }
    }

    pub(super) async fn announce_arrival(&self) {
        if self.state.presence.connect(self.user_id.as_uuid()).await {
            self.publish_own_presence(true).await;
        }
    }

    pub(super) async fn announce_departure(&self) {
        if self.state.presence.disconnect(self.user_id.as_uuid()).await {
            self.publish_own_presence(false).await;
        }
    }

    pub(super) async fn on_heartbeat(&mut self) -> Flow {
        if Instant::now().duration_since(self.last_pong_at) > HEARTBEAT_TIMEOUT {
            return self.close(1001, "heartbeat timeout").await;
        }
        self.send(WsMessage::Ping(Vec::new().into())).await
    }

    /// Ends expired sessions, and drops conversations the user has been removed from.
    pub(super) async fn on_revalidate(&mut self) -> Flow {
        if self.state.auth.authenticate(&self.token).await.is_err() {
            return self.close(1008, "session expired or revoked").await;
        }
        let mut revoked = Vec::new();
        for id in self.subscriptions.iter().copied() {
            if !self.is_member(id).await {
                revoked.push(id);
            }
        }
        for id in revoked {
            self.subscriptions.remove(&id);
            // A failed send leaves the rest for the next check.
            if self.refuse(Some(id), "NOT_FOUND").await.is_break() {
                break;
            }
        }
        Flow::Continue(())
    }
}
