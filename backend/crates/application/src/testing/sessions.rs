//! Fake session repository.

use super::*;

#[async_trait]
impl SessionRepository for FakeStore {
    async fn insert(&self, new: NewSession) -> Result<(), AppError> {
        let mut store = self.0.lock().unwrap();
        if store.deleted.contains(&new.session.user_id) {
            return Err(AppError::Unauthenticated);
        }
        store.deactivated.remove(&new.session.user_id);
        store.session_meta.insert(
            new.session.id,
            SessionMeta {
                last_seen_at: new.session.created_at,
                token_rotated_at: new.session.created_at,
                previous: None,
            },
        );
        store.sessions.push((new.session, new.token_digest, false));
        Ok(())
    }

    async fn touch(&self, session_id: SessionId, now: OffsetDateTime) -> Result<(), AppError> {
        if let Some(meta) = self.0.lock().unwrap().session_meta.get_mut(&session_id) {
            meta.last_seen_at = now;
        }
        Ok(())
    }

    async fn rotate_token(
        &self,
        session_id: SessionId,
        old_digest: &TokenDigest,
        new_digest: &TokenDigest,
        now: OffsetDateTime,
        grace_until: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut store = self.0.lock().unwrap();
        let Some(entry) = store
            .sessions
            .iter_mut()
            .find(|(s, d, revoked)| s.id == session_id && d == old_digest && !revoked)
        else {
            return Ok(false);
        };
        entry.1 = *new_digest;
        let meta = store.session_meta.get_mut(&session_id).unwrap();
        meta.last_seen_at = now;
        meta.token_rotated_at = now;
        meta.previous = Some((*old_digest, grace_until));
        Ok(true)
    }

    async fn find_active(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Option<ActiveSession>, AppError> {
        let store = self.0.lock().unwrap();
        let found = store.sessions.iter().find_map(|(s, d, revoked)| {
            let meta = store.session_meta.get(&s.id)?;
            let via_previous = meta
                .previous
                .is_some_and(|(previous, until)| &previous == digest && now < until);
            ((d == digest || via_previous)
                && !revoked
                && !s.is_expired_at(now)
                && !store.deactivated.contains(&s.user_id)
                && !store.suspended.contains_key(&s.user_id)
                && !store.deleted.contains(&s.user_id))
            .then_some((s, meta, via_previous))
        });
        Ok(found.and_then(|(s, meta, via_previous_token)| {
            store
                .users
                .iter()
                .find(|(u, _)| u.id == s.user_id)
                .map(|(u, _)| ActiveSession {
                    session: s.clone(),
                    user: u.clone(),
                    last_seen_at: meta.last_seen_at,
                    token_rotated_at: meta.token_rotated_at,
                    via_previous_token,
                })
        }))
    }

    async fn list_active(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<Vec<Session>, AppError> {
        let store = self.0.lock().unwrap();
        Ok(store
            .sessions
            .iter()
            .filter(|(s, _, revoked)| s.user_id == user_id && !revoked && !s.is_expired_at(now))
            .map(|(s, _, _)| s.clone())
            .collect())
    }

    async fn revoke(
        &self,
        user_id: UserId,
        session_id: SessionId,
        _now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut store = self.0.lock().unwrap();
        match store
            .sessions
            .iter_mut()
            .find(|(s, _, revoked)| s.id == session_id && s.user_id == user_id && !*revoked)
        {
            Some(entry) => {
                entry.2 = true;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    async fn update_password_and_revoke_other_sessions(
        &self,
        user_id: UserId,
        current_session_id: SessionId,
        password_hash: String,
        _now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut store = self.0.lock().unwrap();
        let (_, hash) = store
            .users
            .iter_mut()
            .find(|(user, _)| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        *hash = password_hash;
        for (session, _, revoked) in &mut store.sessions {
            if session.user_id == user_id && session.id != current_session_id {
                *revoked = true;
            }
        }
        Ok(())
    }
}
