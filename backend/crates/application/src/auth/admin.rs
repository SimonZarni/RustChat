//! Instance administration.

use super::*;

impl AuthService {
    pub(super) fn require_instance_admin(&self, actor: UserId) -> Result<(), AppError> {
        self.instance_admin_ids
            .contains(&actor)
            .then_some(())
            .ok_or(AppError::InstanceAdminRequired)
    }

    pub async fn list_instance_users(
        &self,
        actor: UserId,
    ) -> Result<Vec<crate::ports::AdminUser>, AppError> {
        self.require_instance_admin(actor)?;
        let mut users = self.users.list_admin_users(100).await?;
        for user in &mut users {
            user.is_instance_admin = self.instance_admin_ids.contains(&user.user.id);
        }
        Ok(users)
    }

    /// Instance administration history, newest first. Administrators only.
    pub async fn list_instance_audit(
        &self,
        actor: UserId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<crate::ports::AuditPage, AppError> {
        self.require_instance_admin(actor)?;
        self.users
            .list_admin_audit(before, limit.clamp(1, 100))
            .await
    }

    pub async fn set_user_suspended(
        &self,
        actor: UserId,
        target: UserId,
        suspended: bool,
    ) -> Result<crate::ports::AdminUser, AppError> {
        self.require_instance_admin(actor)?;
        if actor == target {
            return Err(AppError::CannotSuspendSelf);
        }
        if self.instance_admin_ids.contains(&target) {
            return Err(AppError::CannotModifyInstanceAdmin);
        }
        let mut user = self
            .users
            .set_user_suspended(actor, target, suspended, self.clock.now())
            .await?;
        user.is_instance_admin = false;
        Ok(user)
    }
}
