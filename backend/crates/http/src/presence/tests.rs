use super::*;

#[tokio::test]
async fn multiple_sockets_produce_one_online_and_one_offline_transition() {
    let tracker = PresenceTracker::default();
    let user = Uuid::now_v7();
    assert!(tracker.connect(user).await);
    assert!(!tracker.connect(user).await);
    assert!(tracker.online_among(&[user]).await.contains(&user));
    assert!(!tracker.disconnect(user).await);
    assert!(tracker.online_among(&[user]).await.contains(&user));
    assert!(tracker.disconnect(user).await);
    assert!(tracker.online_among(&[user]).await.is_empty());
}

#[tokio::test]
async fn disconnecting_an_unknown_user_is_not_a_transition() {
    assert!(!PresenceTracker::default().disconnect(Uuid::now_v7()).await);
}
