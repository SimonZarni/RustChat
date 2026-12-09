use super::push_target;
use uuid::Uuid;

#[test]
fn push_targets_point_to_the_message_or_inbox() {
    let id = Uuid::nil();
    assert_eq!(
        push_target("direct_message", id),
        format!("/?message_notification={id}")
    );
    assert_eq!(
        push_target("mention", id),
        format!("/?message_notification={id}")
    );
    assert_eq!(push_target("friend_request", id), "/?notifications=1");
}
