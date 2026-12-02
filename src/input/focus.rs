use std::cell::RefCell;

use crate::Key;

use super::KeyHandler;

// the text input that typed keys go to, and what it does with them
struct Focus {
    id: &'static str,
    on_key: KeyHandler,
    captures_arrows: bool,
}

thread_local! {
    // only one text input takes keys at a time
    static FOCUS: RefCell<Option<Focus>> = const { RefCell::new(None) };
}

pub fn set(id: &'static str, on_key: KeyHandler) {
    set_with_arrows(id, on_key, false);
}

pub(crate) fn set_with_arrows(id: &'static str, on_key: KeyHandler, captures_arrows: bool) {
    FOCUS.set(Some(Focus {
        id,
        on_key,
        captures_arrows,
    }));
}

pub fn clear() {
    FOCUS.set(None);
}

pub fn has(id: &'static str) -> bool {
    FOCUS.with_borrow(|focus| matches!(focus, Some(focus) if focus.id == id))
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
