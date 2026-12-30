mod field;
mod fields;
mod motion;
mod targets;

use std::rc::Rc;
use std::time::Duration;

use crate::graphics::{Area, Renderer};
use crate::input::{Target, focus};
use crate::{Color, Key, Size, Text};

use super::Widget;

use field::Field;

// shared, so the key handler kept after a redraw still reaches it
pub type TextHandler = Rc<dyn Fn(String)>;
pub type OnKeyHandler = Rc<dyn Fn(Key) -> bool>;

const CURSOR_WIDTH: f32 = 1.5;

pub struct TextInput {
    // the view builds a fresh input on every redraw, so the text is kept under this name
    id: &'static str,

    placeholder: String,
    size: f32,
    color: Color,
    width: Size,
    animation: Option<(Color, Duration)>,

    // shows a dot in place of each letter
    password: bool,

    // takes the keyboard as soon as it is drawn, without a click
    focused: bool,

    on_change: Option<TextHandler>,
    on_submit: Option<TextHandler>,
    on_key: Option<OnKeyHandler>,
    repeat_vertical_arrows: bool,
}

impl TextInput {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            placeholder: String::new(),
            size: 16.0,
            color: Color::BLACK,
            width: Size::Parent,
            animation: None,
            password: false,
            focused: false,
            on_change: None,
            on_submit: None,
            on_key: None,
            repeat_vertical_arrows: false,
        }
    }

    pub fn width(mut self, width: impl Into<Size>) -> Self {
        self.width = width.into();

        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;

        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;

        self
    }

    /// Animates the placeholder and caret, and blinks the caret while focused.
    pub fn animated(mut self, caret_color: Color, duration: Duration) -> Self {
        self.animation = Some((caret_color, duration));

        self
    }

    // shown faded while the input is empty
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();

        self
    }

    pub fn password(mut self) -> Self {
        self.password = true;

        self
    }

    pub fn focused(mut self) -> Self {
        self.focused = true;

        self
    }

    /// Clears keyboard focus when this input currently owns it.
    ///
    /// This is useful for transient panels whose input must not keep
    /// consuming keyboard events after the panel closes.
    pub fn clear_focus(id: &'static str) {
        if focus::has(id) {
            focus::clear();
        }
    }

    // replaces what the input holds, with the cursor at the end
    pub fn set_text(id: &'static str, text: &str) {
        let field = Field {
            text: String::from(text),
            cursor: text.chars().count(),
        };

        fields::set(id, field);
        motion::reset(id);
    }

    // runs after every change to the text, with the whole new text
    pub fn on_change(mut self, handler: impl Fn(String) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));

        self
    }

    // runs when Enter is pressed
    pub fn on_submit(mut self, handler: impl Fn(String) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));

        self
    }

    /// Handles selected keys before the text field's normal editing logic.
    /// Return true when the custom handler consumed the key.
    pub fn on_key(mut self, handler: impl Fn(Key) -> bool + 'static) -> Self {
        self.on_key = Some(Rc::new(handler));
        self
    }

    /// Deliver repeated Up and Down events to this field's custom key handler.
    pub fn repeat_vertical_arrows(mut self) -> Self {
        self.repeat_vertical_arrows = true;
        self
    }

    // the text as it is drawn, which hides a password
    fn shown(&self, text: &str) -> String {
        if !self.password {
            return String::from(text);
        }

        "•".repeat(text.chars().count())
    }

    fn label(&self, content: impl Into<String>, color: Color) -> Text {
        Text::new(content).size(self.size).color(color)
    }

    fn cursor_offset(&self, field: &Field, area: Area) -> f32 {
        let before = self.label(self.shown(&field.before_cursor()), self.color);
        before.width().resolve(area.width)
    }
}

impl Widget for TextInput {
    fn width(&self) -> Size {
        self.width
    }

    fn height(&self) -> Size {
        self.label("", self.color).height()
    }

    fn draw(&self, renderer: &mut Renderer, area: Area) {
        let field = fields::get(self.id);
        let focused = focus::has(self.id);
        let empty = field.text.is_empty();
        let mut placeholder = if empty { 1.0 } else { 0.0 };
        let mut cursor = focused.then(|| (self.cursor_offset(&field, area), self.color, 0.0));
        let mut text_area = area;
        if let Some((color, duration)) = self.animation {
            let focused = focused || self.focused;
            let target = self.cursor_offset(&field, area);
            let state = motion::sample(self.id, &field, focused, target, duration);
            placeholder = state.placeholder;
            let scroll = (state.x + CURSOR_WIDTH - area.width).max(0.0);
            text_area.x -= scroll;
            cursor = focused.then(|| (state.x, opacity(color, state.caret), CURSOR_WIDTH * 0.5));
        }
        // text longer than the input is cut off at its edge
        let mut inside = renderer.group();

        if placeholder > 0.0 {
            self.label(
                self.placeholder.as_str(),
                opacity(self.color, 0.5 * placeholder),
            )
            .draw(&mut inside, area);
        }
        if !empty {
            self.label(self.shown(&field.text), self.color)
                .draw(&mut inside, text_area);
        }
        if let Some((offset, color, radius)) = cursor {
            let caret = Area::new(text_area.x + offset, area.y, CURSOR_WIDTH, area.height);
            inside.rectangle(caret, color, radius.into());
        }

        renderer.clip(inside, area, 0.0.into());
    }

    fn collect_targets(&self, area: Area, targets: &mut Vec<Target>) {
        targets::collect_targets(self, area, targets);
    }
}

fn opacity(color: Color, amount: f32) -> Color {
    Color::rgba(
        color.r,
        color.g,
        color.b,
        (f32::from(color.a) * amount).round() as u8,
    )
}
