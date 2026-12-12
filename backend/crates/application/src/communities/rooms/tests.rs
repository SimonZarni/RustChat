use super::*;

#[test]
fn room_names_round_trip() {
    let id = Uuid::now_v7();
    for room in [
        VoiceRoomName::Channel(ChannelId::from_uuid(id)),
        VoiceRoomName::Conversation(ConversationId::from_uuid(id)),
    ] {
        assert_eq!(VoiceRoomName::parse(&room.to_string()), Some(room));
    }
}

#[test]
fn other_rooms_are_not_recognised() {
    for name in ["", "lobby", "rustchat-", "rustchat-conv-nope"] {
        assert_eq!(VoiceRoomName::parse(name), None, "{name}");
    }
}
