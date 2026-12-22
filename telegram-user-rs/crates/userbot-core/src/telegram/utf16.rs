use crate::domain::Entity;

/// Longueur d'une chaîne en unités UTF-16 (comme les offsets Telegram).
pub fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

pub fn utf16_offset_to_byte_index(value: &str, utf16_offset: usize) -> Option<usize> {
    let mut units = 0usize;
    for (byte_index, ch) in value.char_indices() {
        if units == utf16_offset {
            return Some(byte_index);
        }
        let width = ch.len_utf16();
        if units + width > utf16_offset {
            return None;
        }
        units += width;
    }
    (units == utf16_offset).then_some(value.len())
}

/// Convertit un index d'octets UTF-8 en offset UTF-16.
pub fn byte_index_to_utf16_offset(value: &str, byte_index: usize) -> Option<usize> {
    if byte_index > value.len() || !value.is_char_boundary(byte_index) {
        return None;
    }
    Some(utf16_len(&value[..byte_index]))
}

/// Tronque une chaîne à `max_units` unités UTF-16 ; retourne le préfixe et le drapeau de troncature.
pub fn truncate_utf16(value: &str, max_units: usize) -> (&str, bool) {
    if utf16_len(value) <= max_units {
        return (value, false);
    }
    let mut units = 0usize;
    let mut end = 0usize;
    for (byte_index, ch) in value.char_indices() {
        let width = ch.len_utf16();
        if units + width > max_units {
            break;
        }
        units += width;
        end = byte_index + ch.len_utf8();
    }
    (&value[..end], true)
}

/// Découpe une chaîne par unités UTF-16 (start et length en unités UTF-16).
pub fn slice_utf16(value: &str, start_units: usize, length_units: usize) -> Option<&str> {
    let start = utf16_offset_to_byte_index(value, start_units)?;
    let end = utf16_offset_to_byte_index(value, start_units.checked_add(length_units)?)?;
    (start <= end).then_some(&value[start..end])
}

/// Découpe les entités d'un message complet sur la sous-chaîne réellement stockée.
///
/// Les offsets et longueurs Telegram sont en unités UTF-16. `start_index_utf16`
/// peut être fourni lorsque l'appelant connaît déjà la position de `slice`.
pub fn slice_entities(
    entities: &[Entity],
    full_text: &str,
    slice: &str,
    start_index_utf16: Option<usize>,
) -> Option<Vec<Entity>> {
    if entities.is_empty() || slice.is_empty() {
        return None;
    }
    let start = match start_index_utf16 {
        Some(index) => index,
        None => {
            let byte_index = full_text.find(slice)?;
            byte_index_to_utf16_offset(full_text, byte_index)?
        }
    };
    let end = start.checked_add(utf16_len(slice))?;

    let mut sliced = Vec::new();
    for entity in entities {
        let entity_start = usize::try_from(entity.offset).ok()?;
        let entity_len = usize::try_from(entity.length).ok()?;
        let entity_end = entity_start.checked_add(entity_len)?;
        if entity_start >= start && entity_end <= end {
            let mut clone = entity.clone();
            clone.offset = i32::try_from(entity_start - start).ok()?;
            sliced.push(clone);
        }
    }
    (!sliced.is_empty()).then_some(sliced)
}

/// Tronque une réponse à `limit` unités UTF-16 et retire les entités hors limites.
pub fn truncate_entities(entities: &mut Vec<Entity>, text_utf16_len: usize) {
    entities.retain(|entity| {
        let start = usize::try_from(entity.offset).unwrap_or(usize::MAX);
        let len = usize::try_from(entity.length).unwrap_or(usize::MAX);
        start
            .checked_add(len)
            .is_some_and(|end| end <= text_utf16_len)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold(offset: i32, length: i32) -> Entity {
        Entity::new("MessageEntityBold", offset, length)
    }

    #[test]
    fn utf16_offsets_handle_emoji_and_accents() {
        let text = "a😀é";
        assert_eq!(utf16_len(text), 4);
        assert_eq!(utf16_offset_to_byte_index(text, 0), Some(0));
        assert_eq!(utf16_offset_to_byte_index(text, 1), Some(1));
        assert_eq!(utf16_offset_to_byte_index(text, 2), None); // milieu de la paire
        assert_eq!(utf16_offset_to_byte_index(text, 3), Some(5));
        assert_eq!(utf16_offset_to_byte_index(text, 4), Some(7));
        assert_eq!(byte_index_to_utf16_offset(text, 5), Some(3));
        assert_eq!(byte_index_to_utf16_offset(text, 2), None); // milieu UTF-8 de 😀
    }

    #[test]
    fn slice_utf16_and_truncate_keep_valid_boundaries() {
        let text = "👍 bonjour";
        assert_eq!(slice_utf16(text, 0, 2), Some("👍"));
        assert_eq!(slice_utf16(text, 3, 7), Some("bonjour"));
        assert_eq!(slice_utf16(text, 1, 1), None);
        let (prefix, truncated) = truncate_utf16("a😀b", 3);
        assert_eq!(prefix, "a😀");
        assert!(truncated);
        let (prefix, truncated) = truncate_utf16("demo", 10);
        assert_eq!(prefix, "demo");
        assert!(!truncated);
    }

    #[test]
    fn slice_entities_uses_utf16_offsets() {
        let full = "ok 😀 cible";
        let slice = "cible";
        let entities = vec![
            bold(0, 2),
            Entity::new("MessageEntityItalic", 6, 5),
            Entity::new("MessageEntityBold", 0, 10),
        ];
        let sliced = slice_entities(&entities, full, slice, None).unwrap_or_default();
        assert_eq!(sliced.len(), 1);
        assert_eq!(sliced[0].class_name, "MessageEntityItalic");
        assert_eq!(sliced[0].offset, 0);
        assert_eq!(sliced[0].length, 5);
    }

    #[test]
    fn truncate_entities_drops_out_of_bounds() {
        let mut entities = vec![bold(0, 3), bold(2, 5)];
        truncate_entities(&mut entities, 4);
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].offset, 0);
    }
}
