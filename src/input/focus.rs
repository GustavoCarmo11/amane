use std::cell::RefCell;

use crate::Key;

use super::KeyHandler;

// the text input that typed keys go to, and what it does with them
struct Focus {
    id: &'static str,
    on_key: KeyHandler,
    captures_arrows: bool,
    repeat_vertical_arrows: bool,
}

thread_local! {
    // only one text input takes keys at a time
    static FOCUS: RefCell<Option<Focus>> = const { RefCell::new(None) };
}

pub fn set(id: &'static str, on_key: KeyHandler) {
    set_with_arrows(id, on_key, false, false);
}

pub(crate) fn set_with_arrows(
    id: &'static str,
    on_key: KeyHandler,
    captures_arrows: bool,
    repeat_vertical_arrows: bool,
) {
    FOCUS.set(Some(Focus {
        id,
        on_key,
        captures_arrows,
        repeat_vertical_arrows,
    }));
}

pub fn clear() {
    FOCUS.set(None);
}

pub fn has(id: &'static str) -> bool {
    FOCUS.with_borrow(|focus| matches!(focus, Some(focus) if focus.id == id))
}

pub(crate) fn send_navigation_repeat(key: Key) -> bool {
    if !matches!(key, Key::Up | Key::Down)
        || !FOCUS.with_borrow(|focus| {
            focus
                .as_ref()
                .is_some_and(|input| input.captures_arrows && input.repeat_vertical_arrows)
        })
    {
        return false;
    }
    send(key)
}

// returns whether a text input took the key
pub fn send(key: Key) -> bool {
    // Tab and unknown keys belong to the window. Up/Down are also passed
    // through unless the focused field explicitly handles arrow navigation.
    if matches!(key, Key::Tab | Key::BackTab | Key::Other) {
        return false;
    }
    if matches!(key, Key::Up | Key::Down)
        && !FOCUS.with_borrow(|focus| matches!(focus, Some(focus) if focus.captures_arrows))
    {
        return false;
    }

    // copied out first, so the handler is free to change the focus itself
    let on_key = FOCUS.with_borrow(|focus| focus.as_ref().map(|focus| focus.on_key.clone()));

    let Some(on_key) = on_key else {
        return false;
    };

    on_key(key);

    // escape leaves the input and still reaches the window, which may want to close
    key != Key::Escape
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn only_opted_in_focused_fields_receive_repeated_vertical_arrows() {
        let last = Rc::new(Cell::new(None));
        let handler: KeyHandler = Rc::new({
            let last = last.clone();
            move |key| last.set(Some(key))
        });
        set_with_arrows("repeat-test", handler.clone(), true, false);
        assert!(!send_navigation_repeat(Key::Down));
        assert_eq!(last.get(), None);

        set_with_arrows("repeat-test", handler, true, true);
        for key in [Key::Enter, Key::Left, Key::Backspace, Key::Character('a')] {
            assert!(!send_navigation_repeat(key));
        }
        assert!(send_navigation_repeat(Key::Down));
        assert_eq!(last.get(), Some(Key::Down));
        assert!(send_navigation_repeat(Key::Up));
        assert_eq!(last.get(), Some(Key::Up));

        clear();
        assert!(!send_navigation_repeat(Key::Down));
    }
}
