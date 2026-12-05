use std::any::TypeId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Animation, Easing, changes};

use super::Field;

const BLINK_INTERVAL: Duration = Duration::from_millis(500);

struct Blink;

struct Motion {
    x: Animation<f32>,
    caret: Animation<f32>,
    placeholder: Animation<f32>,
    cursor: usize,
    visible: bool,
    blink_at: Option<Instant>,
}

pub(super) struct Sample {
    pub x: f32,
    pub caret: f32,
    pub placeholder: f32,
}

thread_local! {
    static INPUTS: RefCell<HashMap<&'static str, Motion>> = RefCell::new(HashMap::new());
}

pub(super) fn reset(id: &'static str) {
    INPUTS.with_borrow_mut(|inputs| inputs.remove(id));
}

pub(super) fn sample(
    id: &'static str,
    field: &Field,
    focused: bool,
    x: f32,
    duration: Duration,
) -> Sample {
    let placeholder = if field.text.is_empty() { 1.0 } else { 0.0 };
    INPUTS.with_borrow_mut(|inputs| {
        let motion = inputs.entry(id).or_insert_with(|| Motion {
            x: Animation::new(x).duration(duration).easing(Easing::Out),
            caret: Animation::new(1.0).duration(duration),
            placeholder: Animation::new(placeholder).duration(duration),
            cursor: field.cursor,
            visible: true,
            blink_at: None,
        });

        if focused {
            changes::note_read(TypeId::of::<Blink>());
            motion.update_blink(field.cursor, Instant::now(), arm_timer);
        } else {
            motion.blink_at = None;
        }
        motion.x.to(x);
        motion.caret.to(if motion.visible { 1.0 } else { 0.0 });
        motion.placeholder.to(placeholder);

        Sample {
            x: motion.x.value(),
            caret: motion.caret.value(),
            placeholder: motion.placeholder.value(),
        }
    })
}

impl Motion {
    fn update_blink(&mut self, cursor: usize, now: Instant, arm: impl FnOnce(Instant)) {
        if self.cursor != cursor || self.blink_at.is_none() {
            self.visible = true;
        } else if self.blink_at.is_some_and(|deadline| now >= deadline) {
            self.visible = !self.visible;
        } else {
            return;
        }
        self.cursor = cursor;
        let deadline = now + BLINK_INTERVAL;
        self.blink_at = Some(deadline);
        arm(deadline);
    }
}

fn arm_timer(deadline: Instant) {
    static TIMER: OnceLock<mpsc::Sender<Instant>> = OnceLock::new();
    let timer = TIMER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Instant>();
        thread::spawn(move || {
            while let Ok(mut deadline) = receiver.recv() {
                loop {
                    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    {
                        Ok(new) => deadline = new,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            changes::mark(TypeId::of::<Blink>());
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        });
        sender
    });
    let _ = timer.send(deadline);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_restores_the_caret_and_restarts_its_blink() {
        let start = Instant::now();
        let mut state = Motion {
            x: Animation::new(0.0),
            caret: Animation::new(1.0),
            placeholder: Animation::new(0.0),
            cursor: 0,
            visible: true,
            blink_at: None,
        };
        state.update_blink(0, start, |_| {});
        state.update_blink(0, start + BLINK_INTERVAL, |_| {});
        assert!(!state.visible);

        let typed_at = start + BLINK_INTERVAL + Duration::from_millis(20);
        state.update_blink(1, typed_at, |deadline| {
            assert_eq!(deadline, typed_at + BLINK_INTERVAL)
        });
        assert!(state.visible);
        state.update_blink(
            1,
            typed_at + BLINK_INTERVAL - Duration::from_millis(1),
            |_| {
                panic!("the caret should remain visible after typing");
            },
        );
        assert!(state.visible);
    }
}
