//! Playlists: the list (with create) and the detail page (rename, delete, remove tracks, play).

pub mod detail;
pub mod list;

use crate::i18n::Msg;

/// The name as it is sent: trimmed, 1 to 200 characters (the backend's rule), else a catalogue message.
pub fn validate_name(name: &str) -> Result<String, Msg> {
    let name = name.trim();
    match name.chars().count() {
        0 => Err(Msg::EnterPlaylistName),
        1..=200 => Ok(name.to_owned()),
        _ => Err(Msg::PlaylistNameTooLong),
    }
}

/// Translate a neighbouring display move to the stored-order anchor used by the API.
pub fn move_anchor(
    ids: &[String],
    index: usize,
    up: bool,
    reversed: bool,
) -> Option<aether_api_types::playlists::MoveItemBody> {
    if index >= ids.len() {
        return None;
    }
    let target = if up {
        index.checked_sub(1)?
    } else {
        index.checked_add(1)?
    };
    if target >= ids.len() {
        return None;
    }
    let mut stored = ids.to_vec();
    stored.swap(index, target);
    if reversed {
        stored.reverse();
    }
    let position = if reversed {
        ids.len() - 1 - target
    } else {
        target
    };
    Some(aether_api_types::playlists::MoveItemBody {
        after_item_id: position.checked_sub(1).and_then(|i| stored.get(i).cloned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_use_item_ids_and_stored_order_even_when_display_is_reversed() {
        let ids: Vec<String> = ["item-A", "item-B", "item-C"].map(str::to_owned).into();
        let anchor = |i, up, rev| move_anchor(&ids, i, up, rev).unwrap().after_item_id;
        assert_eq!(anchor(1, true, false), None);
        assert_eq!(anchor(1, false, false).as_deref(), Some("item-C"));
        assert_eq!(anchor(2, true, false).as_deref(), Some("item-A"));
        assert_eq!(anchor(0, false, false).as_deref(), Some("item-B"));
        assert_eq!(anchor(2, true, true).as_deref(), Some("item-B"));
        assert_eq!(anchor(1, false, true), None);
        assert_eq!(anchor(1, true, true).as_deref(), Some("item-A"));
        assert_eq!(move_anchor(&ids, 0, true, false), None);
        assert_eq!(move_anchor(&ids, 2, false, false), None);
        assert_eq!(move_anchor(&ids, 3, true, true), None);
        assert_eq!(move_anchor(&[], 0, false, false), None);
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(validate_name(""), Err(Msg::EnterPlaylistName));
        assert_eq!(validate_name("   "), Err(Msg::EnterPlaylistName));
        assert_eq!(validate_name("  Road trip ").unwrap(), "Road trip");
        assert!(validate_name(&"x".repeat(200)).is_ok());
        assert_eq!(
            validate_name(&"x".repeat(201)),
            Err(Msg::PlaylistNameTooLong)
        );
        // Characters, not bytes.
        assert!(validate_name(&"ż".repeat(200)).is_ok());
    }
}
