mod mpris;
mod player;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::services::worker;
use crate::{Bus, Service};

pub use player::MediaPlayer;

#[derive(Default, PartialEq, Eq)]
pub struct Media {
    players: Vec<MediaPlayer>,

    // the player the single-player methods show and control
    active: Option<usize>,
}

impl Service for Media {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {
        let bus = Bus::session();
        let names = bus.signals("org.freedesktop.DBus", "NameOwnerChanged");
        let properties = bus.signals("org.freedesktop.DBus.Properties", "PropertiesChanged");

        // Coalesce bursts of changes into a single pending refresh.
        let (changed, pending) = mpsc::sync_channel(1);
        let names_changed = changed.clone();
        thread::spawn(move || {
            for signal in names {
                if signal
                    .arguments()
                    .first()
                    .is_some_and(|name| mpris::is_player(name.text()))
                {
                    let _ = names_changed.try_send(());
                }
            }
        });
        let properties_changed = changed.clone();
        thread::spawn(move || {
            for signal in properties {
                if signal.path() == mpris::PATH
                    && signal.arguments().first().is_some_and(|interface| {
                        matches!(interface.text(), mpris::INTERFACE | mpris::ROOT_INTERFACE)
                    })
                {
                    let _ = properties_changed.try_send(());
                }
            }
        });

        // Keep polling for position and for players that omit change signals.
        let interval = Duration::from_secs(1);
        loop {
            let before = Self::read().active().map(|player| player.name.clone());
            let fresh = Self::query(before);
            if *Self::read() != fresh {
                *Self::write() = fresh;
            }
            // Keep a sender alive even if neither signal subscription is available.
            if pending.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Disconnected) {
                break;
            }
        }
        drop(changed);
    }

    fn update(&mut self) -> bool {
        let fresh = Self::query(self.active().map(|player| player.name.clone()));
        if *self == fresh {
            return false;
        }
        *self = fresh;
        true
    }
}

impl Media {
    fn query(before: Option<String>) -> Self {
        let players = mpris::names()
            .into_iter()
            .filter_map(|name| MediaPlayer::read(&name))
            .collect();
        let mut fresh = Self {
            players,
            active: None,
        };
        fresh.active = fresh.choose_active(before.as_deref());
        fresh
    }

    // every open player, in the same order on every poll
    pub fn players(&self) -> &[MediaPlayer] {
        &self.players
    }

    // the one playing, or the one shown last, or the first; none when no player is open
    pub fn active(&self) -> Option<&MediaPlayer> {
        self.players.get(self.active?)
    }

    // empty when no player is open
    pub fn title(&self) -> &str {
        self.active().map_or("", MediaPlayer::title)
    }

    pub fn artist(&self) -> &str {
        self.active().map_or("", MediaPlayer::artist)
    }

    // usually a file:// or https:// link to the cover
    pub fn art_url(&self) -> &str {
        self.active().map_or("", MediaPlayer::art_url)
    }

    pub fn playing(&self) -> bool {
        self.active().is_some_and(MediaPlayer::playing)
    }

    pub fn position(&self) -> Duration {
        self.active().map_or(Duration::ZERO, MediaPlayer::position)
    }

    pub fn length(&self) -> Duration {
        self.active().map_or(Duration::ZERO, MediaPlayer::length)
    }

    pub fn play_pause() {
        send_to_active("PlayPause");
    }

    pub fn next() {
        send_to_active("Next");
    }

    pub fn previous() {
        send_to_active("Previous");
    }

    // a paused player stays active, so pausing doesn't make the bar jump to another one
    fn choose_active(&self, before: Option<&str>) -> Option<usize> {
        if let Some(playing) = self.players.iter().position(MediaPlayer::playing) {
            return Some(playing);
        }

        if let Some(before) = before
            && let Some(kept) = self.players.iter().position(|player| player.name == before)
        {
            return Some(kept);
        }

        if self.players.is_empty() {
            return None;
        }

        Some(0)
    }
}

fn send_to_active(method: &'static str) {
    worker::run(move || {
        // the name is copied out, so the lock is let go before waiting on the player
        let name = Media::read().active().map(|player| player.name.clone());

        // with no player open there is nothing to control
        let Some(name) = name else {
            return;
        };

        mpris::send(&name, method);
    });
}
