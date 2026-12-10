//! Fake user repository.

use super::*;

#[async_trait]
impl UserRepository for FakeStore {
    async fn create(&self, user: NewUser) -> Result<CreateUserOutcome, AppError> {
        let mut store = self.0.lock().unwrap();
        if store.users.iter().any(|(u, _)| u.username == user.username) {
            return Ok(CreateUserOutcome::UsernameTaken);
        }
        let record = User {
            id: user.id,
            username: user.username,
            created_at: user.created_at,
        };
        if let Some(email) = user.email {
            store.emails.insert(record.id, (email, None));
        }
        store.users.push((record, user.password_hash));
        Ok(CreateUserOutcome::Created)
    }

    async fn find_credentials(
        &self,
        username: &Username,
    ) -> Result<Option<UserCredentials>, AppError> {
        let store = self.0.lock().unwrap();
        Ok(store
            .users
            .iter()
            .find(|(u, _)| &u.username == username && !store.deleted.contains(&u.id))
            .map(|(u, hash)| UserCredentials {
                user: u.clone(),
                password_hash: hash.clone(),
            }))
    }

    async fn find_discoverable(
        &self,
        _caller: UserId,
        username: &Username,
    ) -> Result<Option<User>, AppError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .users
            .iter()
            .find(|(u, _)| &u.username == username)
            .map(|(u, _)| u.clone()))
    }

    async fn find_profile_for_caller(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<rustchat_domain::identity::UserProfile>, AppError> {
        let store = self.0.lock().unwrap();
        let Some((user, _)) = store.users.iter().find(|(u, _)| &u.username == username) else {
            return Ok(None);
        };
        let privacy = store.privacy.get(&user.id).copied().unwrap_or_default();
        if caller != user.id
            && !(privacy.discoverable && privacy.visibility == ProfileVisibility::Everyone)
        {
            return Ok(None);
        }
        Ok(Some(rustchat_domain::identity::UserProfile {
            user_id: user.id,
            username: user.username.clone(),
            display_name: user.username.to_string(),
            bio: String::new(),
            updated_at: user.created_at,
        }))
    }

    async fn update_username(
        &self,
        user_id: UserId,
        username: &Username,
    ) -> Result<User, AppError> {
        let mut store = self.0.lock().unwrap();
        if store
            .users
            .iter()
            .any(|(user, _)| user.username == *username && user.id != user_id)
        {
            return Err(AppError::UsernameTaken);
        }
        let (user, _) = store
            .users
            .iter_mut()
            .find(|(user, _)| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        user.username = username.clone();
        Ok(user.clone())
    }

    async fn get_profile(
        &self,
        user_id: UserId,
    ) -> Result<rustchat_domain::identity::UserProfile, AppError> {
        let store = self.0.lock().unwrap();
        let (user, _) = store
            .users
            .iter()
            .find(|(user, _)| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        Ok(rustchat_domain::identity::UserProfile {
            user_id,
            username: user.username.clone(),
            display_name: user.username.to_string(),
            bio: String::new(),
            updated_at: user.created_at,
        })
    }

    async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
        now: OffsetDateTime,
    ) -> Result<rustchat_domain::identity::UserProfile, AppError> {
        let store = self.0.lock().unwrap();
        let (user, _) = store
            .users
            .iter()
            .find(|(user, _)| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        Ok(rustchat_domain::identity::UserProfile {
            user_id,
            username: user.username.clone(),
            display_name: display_name.to_owned(),
            bio: bio.to_owned(),
            updated_at: now,
        })
    }

    async fn get_privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError> {
        if !self
            .0
            .lock()
            .unwrap()
            .users
            .iter()
            .any(|(user, _)| user.id == user_id)
        {
            return Err(AppError::NotFound);
        }
        Ok(self
            .0
            .lock()
            .unwrap()
            .privacy
            .get(&user_id)
            .copied()
            .unwrap_or_default())
    }

    async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError> {
        let mut store = self.0.lock().unwrap();
        if !store.users.iter().any(|(user, _)| user.id == user_id) {
            return Err(AppError::NotFound);
        }
        store.privacy.insert(user_id, privacy);
        Ok(privacy)
    }

    async fn deactivate_account(
        &self,
        user_id: UserId,
        _now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut store = self.0.lock().unwrap();
        if !store.users.iter().any(|(user, _)| user.id == user_id) {
            return Err(AppError::NotFound);
        }
        store.deactivated.insert(user_id);
        for (session, _, revoked) in &mut store.sessions {
            if session.user_id == user_id {
                *revoked = true;
            }
        }
        Ok(())
    }

    async fn delete_account(
        &self,
        user_id: UserId,
        tombstone_username: &Username,
        hash: &str,
        _now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut store = self.0.lock().unwrap();
        let (user, password_hash) = store
            .users
            .iter_mut()
            .find(|(user, _)| user.id == user_id)
            .ok_or(AppError::NotFound)?;
        user.username = tombstone_username.clone();
        *password_hash = hash.to_owned();
        store.deleted.insert(user_id);
        store.deactivated.insert(user_id);
        for (session, _, revoked) in &mut store.sessions {
            if session.user_id == user_id {
                *revoked = true;
            }
        }
        Ok(())
    }

    async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError> {
        let store = self.0.lock().unwrap();
        Ok(match store.emails.get(&user_id) {
            Some((address, verified_at)) => EmailStatus {
                address: Some(address.clone()),
                verified: verified_at.is_some(),
            },
            None => EmailStatus {
                address: None,
                verified: false,
            },
        })
    }

    async fn set_email(
        &self,
        user_id: UserId,
        email: Option<&rustchat_domain::identity::EmailAddress>,
    ) -> Result<(), AppError> {
        let mut store = self.0.lock().unwrap();
        match email {
            Some(email) => {
                store.emails.insert(user_id, (email.clone(), None));
            }
            None => {
                store.emails.remove(&user_id);
            }
        }
        store.verification_tokens.retain(|t| t.user_id != user_id);
        Ok(())
    }

    async fn issue_email_verification_token(
        &self,
        user_id: UserId,
        email: &rustchat_domain::identity::EmailAddress,
        digest: TokenDigest,
        _now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut store = self.0.lock().unwrap();
        match store.emails.get(&user_id) {
            Some((current, None)) if current == email => {}
            _ => return Ok(false),
        }
        store
            .verification_tokens
            .retain(|t| t.user_id != user_id || t.used);
        store.verification_tokens.push(VerificationToken {
            digest,
            user_id,
            email: email.clone(),
            expires_at,
            used: false,
        });
        Ok(true)
    }

    async fn verify_email_with_token(
        &self,
        digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<VerifyEmailOutcome, AppError> {
        let mut store = self.0.lock().unwrap();
        let Some(index) = store
            .verification_tokens
            .iter()
            .position(|t| t.digest == digest && !t.used && t.expires_at > now)
        else {
            return Ok(VerifyEmailOutcome::Invalid);
        };
        let (user_id, email) = {
            let token = &store.verification_tokens[index];
            (token.user_id, token.email.clone())
        };
        let taken = store.emails.iter().any(|(id, (address, verified))| {
            *id != user_id && *address == email && verified.is_some()
        });
        if taken {
            return Ok(VerifyEmailOutcome::AddressInUse);
        }
        store.verification_tokens[index].used = true;
        match store.emails.get_mut(&user_id) {
            Some((current, verified @ None)) if *current == email => {
                *verified = Some(now);
                Ok(VerifyEmailOutcome::Verified)
            }
            _ => Ok(VerifyEmailOutcome::Invalid),
        }
    }

    async fn issue_password_reset_token(
        &self,
        _email: &rustchat_domain::identity::EmailAddress,
        _digest: TokenDigest,
        _now: OffsetDateTime,
        _expires_at: OffsetDateTime,
    ) -> Result<bool, AppError> {
        Ok(false)
    }

    async fn reset_password_with_token(
        &self,
        _digest: TokenDigest,
        _password_hash: String,
        _now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        Ok(false)
    }

    async fn list_admin_audit(
        &self,
        _before: Option<rustchat_domain::identity::AuditEventId>,
        _limit: usize,
    ) -> Result<AuditPage, AppError> {
        Ok(AuditPage {
            events: Vec::new(),
            next_cursor: None,
        })
    }

    async fn list_admin_users(&self, limit: i64) -> Result<Vec<AdminUser>, AppError> {
        let store = self.0.lock().unwrap();
        Ok(store
            .users
            .iter()
            .take(limit as usize)
            .map(|(user, _)| AdminUser {
                user: user.clone(),
                is_instance_admin: false,
                deactivated_at: store
                    .deactivated
                    .contains(&user.id)
                    .then_some(OffsetDateTime::UNIX_EPOCH),
                suspended_at: store.suspended.get(&user.id).copied(),
                deleted_at: store
                    .deleted
                    .contains(&user.id)
                    .then_some(OffsetDateTime::UNIX_EPOCH),
            })
            .collect())
    }

    async fn set_user_suspended(
        &self,
        _actor: UserId,
        target: UserId,
        suspended: bool,
        now: OffsetDateTime,
    ) -> Result<AdminUser, AppError> {
        let mut store = self.0.lock().unwrap();
        let user = store
            .users
            .iter()
            .find(|(user, _)| user.id == target)
            .map(|(user, _)| user.clone())
            .ok_or(AppError::NotFound)?;
        if store.deleted.contains(&target) {
            return Err(AppError::NotFound);
        }
        if suspended {
            store.suspended.insert(target, now);
        } else {
            store.suspended.remove(&target);
        }
        for (session, _, revoked) in &mut store.sessions {
            if session.user_id == target && suspended {
                *revoked = true;
            }
        }
        Ok(AdminUser {
            user,
            is_instance_admin: false,
            deactivated_at: store
                .deactivated
                .contains(&target)
                .then_some(OffsetDateTime::UNIX_EPOCH),
            suspended_at: store.suspended.get(&target).copied(),
            deleted_at: store
                .deleted
                .contains(&target)
                .then_some(OffsetDateTime::UNIX_EPOCH),
        })
    }
}
