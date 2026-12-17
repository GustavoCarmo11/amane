use crate::Key;

// what a text input holds: its text, and where the cursor sits in it
#[derive(Clone, Default)]
pub struct Field {
    pub text: String,

    // counts letters, not bytes
    pub cursor: usize,
}

impl Field {
    // returns whether the text changed, moving the cursor alone does not count
    pub fn apply(&mut self, key: Key) -> bool {
        match key {
            Key::Character(letter) => self.insert(letter),
            Key::Space => self.insert(' '),
            Key::Backspace => self.erase(),
            Key::ControlBackspace => self.erase_word(),
            Key::Left => self.move_to(self.cursor.saturating_sub(1)),
            Key::Right => self.move_to(self.cursor + 1),
            Key::Home => self.move_to(0),
            Key::End => self.move_to(self.length()),
            _ => false,
        }
    }

    pub fn before_cursor(&self) -> String {
        self.text.chars().take(self.cursor).collect()
    }

    fn insert(&mut self, letter: char) -> bool {
        let at = self.byte_index();

        self.text.insert(at, letter);
        self.cursor += 1;

        true
    }

    // removes the letter left of the cursor
    fn erase(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        self.cursor -= 1;

        let at = self.byte_index();

        self.text.remove(at);

        true
    }

    // Ctrl+Backspace removes whitespace immediately before the cursor and
    // then the preceding word, using character positions without slicing UTF-8.
    fn erase_word(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }

        let characters: Vec<char> = self.text.chars().collect();
        let mut start = self.cursor.min(characters.len());

        while start > 0 && characters[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !characters[start - 1].is_whitespace() {
            start -= 1;
        }

        let byte_start = self
            .text
            .char_indices()
            .nth(start)
            .map_or(self.text.len(), |(i, _)| i);
        let byte_end = self.byte_index();
        self.text.replace_range(byte_start..byte_end, "");
        self.cursor = start;

        true
    }

    fn move_to(&mut self, cursor: usize) -> bool {
        self.cursor = cursor.min(self.length());

        false
    }

    fn length(&self) -> usize {
        self.text.chars().count()
    }

    // a String is indexed by bytes, and one letter can take several
    fn byte_index(&self) -> usize {
        match self.text.char_indices().nth(self.cursor) {
            Some((index, _)) => index,
            None => self.text.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_by_letter_not_by_byte() {
        let mut field = Field::default();

        for letter in "héllo".chars() {
            field.apply(Key::Character(letter));
        }

        field.apply(Key::Left);
        field.apply(Key::Left);
        field.apply(Key::Left);

        // the cursor sits after "hé", two letters but three bytes
        assert_eq!(field.before_cursor(), "hé");

        assert!(field.apply(Key::Backspace));
        assert_eq!(field.text, "hllo");

        assert!(!field.apply(Key::Home));
        assert!(!field.apply(Key::Backspace));

        field.apply(Key::End);
        field.apply(Key::Space);

        assert_eq!(field.text, "hllo ");
        assert_eq!(field.cursor, 5);
    }

    #[test]
    fn control_backspace_erases_the_previous_word() {
        let mut field = Field::default();
        for character in "hello world".chars() {
            field.apply(Key::Character(character));
        }

        assert!(field.apply(Key::ControlBackspace));
        assert_eq!(field.text, "hello ");
        assert_eq!(field.cursor, 6);
    }

    #[test]
    fn control_backspace_handles_unicode() {
        let mut field = Field::default();
        for character in "olá mundo".chars() {
            field.apply(Key::Character(character));
        }

        assert!(field.apply(Key::ControlBackspace));
        assert_eq!(field.text, "olá ");
        assert_eq!(field.cursor, 4);
    }
}
