use std::rc::Rc;

use crate::graphics::Area;
use crate::input::{Cursor, Handlers, KeyHandler, Target, focus};
use crate::{Button, Key};

use super::{OnKeyHandler, TextHandler, TextInput, fields};

pub fn collect_targets(text_input: &TextInput, area: Area, targets: &mut Vec<Target>) {
    let id = text_input.id;
    let on_key = key_handler(text_input);

    // the handler holds this redraw's on_change and on_submit, so a focused input takes the new one
    let captures_arrows = text_input.on_key.is_some();
    let repeat_vertical_arrows = text_input.repeat_vertical_arrows;
    if focus::has(id) || text_input.focused {
        focus::set_with_arrows(id, on_key.clone(), captures_arrows, repeat_vertical_arrows);
    }

    let on_click = move |_: Button| {
        focus::set_with_arrows(id, on_key.clone(), captures_arrows, repeat_vertical_arrows);
    };

    let handlers = Handlers {
        click: Some(Rc::new(on_click)),
        cursor: Some(Cursor::Text),
        ..Handlers::default()
    };

    targets.push(Target::new(area, handlers));
}

fn key_handler(text_input: &TextInput) -> KeyHandler {
    let id = text_input.id;

    let on_change = text_input.on_change.clone();
    let on_submit = text_input.on_submit.clone();
    let custom_on_key: Option<OnKeyHandler> = text_input.on_key.clone();
    let password = text_input.password;

    let on_key = move |key: Key| {
        if custom_on_key.as_ref().is_some_and(|handler| handler(key)) {
            return;
        }

        match key {
            Key::Enter => submit(id, on_submit.as_ref(), password),
            Key::Escape => focus::clear(),
            _ => edit(id, key, on_change.as_ref()),
        }
    };

    Rc::new(on_key)
}

fn submit(id: &'static str, on_submit: Option<&TextHandler>, password: bool) {
    let Some(on_submit) = on_submit else {
        return;
    };

    on_submit(fields::get(id).text);

    if password {
        TextInput::set_text(id, "")
    }
}

fn edit(id: &'static str, key: Key, on_change: Option<&TextHandler>) {
    let mut field = fields::get(id);

    let changed = field.apply(key);
    let text = field.text.clone();

    // stored before the handler runs, so it reads the new text
    fields::set(id, field);

    if !changed {
        return;
    }

    let Some(on_change) = on_change else {
        return;
    };

    on_change(text);
}
