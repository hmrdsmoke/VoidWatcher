// GPL-3.0-or-later - see LICENSE file for full terms
// Copyright 2026 Michael Van Auker (HMRDSmoke)
// Do not remove these comments.
// VoidWatcher/src/settings.rs
// src/settings.rs
// Void Watcher's OWN preferences - the first config this applet writes rather
// than borrows. Unlike `config.rs` (which read-only mirrors System76's time
// applet), this namespace belongs to Void Watcher, so it both loads and saves.
//
// Knobs, all local to this applet:
//   - default_reminder_minute: when a to-do with no explicit time nudges you
//     (minutes since midnight; 540 = 9:00 AM). The "you've got something today"
//     morning ping.
//   - reminder_lead_minutes: how long before a to-do's time the notification
//     fires (0 = at the time, 30 = half an hour before).
//   - day_before_minute: when the day-before reminder goes out (minutes since
//     midnight), or None for off - which is how it starts. One notification a
//     day, at that time, listing tomorrow's unchecked to-dos (see
//     app::send_day_before and day::tomorrow_summary). It's extra: every to-do
//     still gets its own reminder on the day, same as without it.
//   - density: the spacing Void Watcher LAYS OUT at, kept in our own namespace
//     so nothing outside overwrites it. This drives the gaps we place between
//     widgets (see app::popup_spacing). It does NOT change the widgets' own
//     internal padding - those read libcosmic's process-global CosmicTk, which
//     an always-on disk watcher rewrites from the system config on any change,
//     so seeding it never holds. We keep our gaps tight here; the popup height
//     absorbs the system density separately (see app::POPUP_HEIGHT).
//
// Field names ARE the on-disk keys - don't rename them without a version bump.
//
// One thing kept by this module is NOT a preference: the last day the
// day-before reminder went out (see `day_before_sent`). Nobody chooses that -
// the applet writes it down for itself so a restart doesn't send the same
// reminder twice. It's a one-line file beside the to-do list:
//   settings:  ~/.config/cosmic/com.github.hmrdsmoke.void-watcher/v1/
//   the note:  ~/.local/share/void-watcher/day-before-sent
// COSMIC has a state store meant for exactly this kind of note, and the note
// is NOT in it on purpose: the store (Flatpak) build couldn't keep it there.
// The sandbox is let into COSMIC's config folder and nowhere else outside its
// own, so a note in the state store would be gone after every restart of the
// applet, and that day's reminder would go out again each time. Our own data
// folder is ours in every build - it's where the to-do file lives too (in the
// store build that's ~/.var/app/com.github.hmrdsmoke.void-watcher/data/).
// Deleting the note is harmless - the worst it costs is one repeated reminder.

use std::path::PathBuf;

use cosmic::cosmic_config::{
    self, Config, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry,
};
use cosmic::cosmic_theme::{Density, Spacing};
use jiff::civil::Date;
use serde::{Deserialize, Serialize};

/// cosmic-config namespace owned by Void Watcher.
pub const CONFIG_ID: &str = "com.github.hmrdsmoke.void-watcher";

/// File name of the note that remembers the last day the day-before reminder
/// went out. All it holds is that day, as an ISO date ("2026-12-08").
const DAY_BEFORE_SENT_FILE: &str = "day-before-sent";

/// Void Watcher's own density setting, stored in our namespace.
///
/// A local mirror of `cosmic_theme::Density` rather than that type directly, so
/// this config's on-disk shape is ours and never entangled with upstream's
/// enum. Converts both ways: `Spacing::from(Density)` for the gaps we place,
/// and `.into()` back to `cosmic_theme::Density` where a libcosmic call wants
/// it. Default is Compact - the tight layout the popup is designed around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LayoutDensity {
    #[default]
    Compact,
    Standard,
    Spacious,
}

impl From<LayoutDensity> for Density {
    fn from(value: LayoutDensity) -> Self {
        match value {
            LayoutDensity::Compact => Density::Compact,
            LayoutDensity::Standard => Density::Standard,
            LayoutDensity::Spacious => Density::Spacious,
        }
    }
}

impl From<Density> for LayoutDensity {
    fn from(value: Density) -> Self {
        match value {
            Density::Compact => LayoutDensity::Compact,
            Density::Standard => LayoutDensity::Standard,
            Density::Spacious => LayoutDensity::Spacious,
        }
    }
}

impl LayoutDensity {
    /// The concrete spacing values this density lays out at. This is what our
    /// view code reads for the gaps it places between widgets.
    pub fn spacing(self) -> Spacing {
        Spacing::from(Density::from(self))
    }

    /// Step to the next density, cycling Compact -> Standard -> Spacious ->
    /// Compact, for a tap-to-advance settings control if one is ever added.
    pub fn next(self) -> Self {
        match self {
            LayoutDensity::Compact => LayoutDensity::Standard,
            LayoutDensity::Standard => LayoutDensity::Spacious,
            LayoutDensity::Spacious => LayoutDensity::Compact,
        }
    }

    /// Short human label for a settings control.
    pub fn label(self) -> &'static str {
        match self {
            LayoutDensity::Compact => "Compact",
            LayoutDensity::Standard => "Standard",
            LayoutDensity::Spacious => "Spacious",
        }
    }
}

/// Void Watcher's saved preferences.
#[derive(Debug, Clone, PartialEq, Eq, CosmicConfigEntry)]
#[version = 1]
pub struct Settings {
    /// Minutes since midnight (0-1439) at which a to-do with no explicit time
    /// reminds you. Default 540 (9:00 AM).
    pub default_reminder_minute: u16,
    /// Minutes before a to-do's time to fire its reminder. Default 30.
    pub reminder_lead_minutes: u16,
    /// Minutes since midnight (0-1439) at which the day-before reminder goes
    /// out: one notification listing tomorrow's unchecked to-dos. `None` = off,
    /// and off is the default - an update should never start sending a
    /// notification nobody asked for.
    pub day_before_minute: Option<u16>,
    /// The spacing Void Watcher lays out at. Ours, so nothing overwrites it.
    /// Default Compact.
    pub density: LayoutDensity,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_reminder_minute: 540,
            reminder_lead_minutes: 30,
            day_before_minute: None,
            density: LayoutDensity::Compact,
        }
    }
}

impl Settings {
    /// Load saved preferences, falling back per-field to the defaults. Never
    /// fails: a missing namespace, missing keys, or a version mismatch all
    /// degrade to defaults rather than taking the applet down.
    pub fn load() -> Self {
        match Config::new(CONFIG_ID, Self::VERSION) {
            Ok(config) => Self::get_entry(&config).unwrap_or_else(|(_, partial)| partial),
            Err(_) => Self::default(),
        }
    }

    /// The spacing values our layout should use, from our own density setting.
    pub fn spacing(&self) -> Spacing {
        self.density.spacing()
    }

    /// A handle to this namespace for writing, or `None` if it can't be opened.
    /// The settings UI uses this with `config.set("key", value)` to persist a
    /// single changed field.
    pub fn config_handle() -> Option<Config> {
        Config::new(CONFIG_ID, Self::VERSION).ok()
    }

    /// Whether the day-before reminder should go out right now.
    ///
    /// `minute_of_day` is the clock (minutes since midnight), `today` the
    /// date, and `sent` the last day it went out. It's due from its
    /// set time until midnight, once: "at or after" rather than "exactly at",
    /// so a machine that was off or asleep at the set time still gets it when
    /// it comes back that same day. A day that was missed entirely is just
    /// skipped - by the next morning that reminder would be describing today,
    /// which today's own reminders already cover.
    pub fn day_before_due(&self, minute_of_day: u16, sent: Option<Date>, today: Date) -> bool {
        self.day_before_minute
            .is_some_and(|at| minute_of_day >= at && sent != Some(today))
    }
}

/// Where the note is kept: `$XDG_DATA_HOME/void-watcher/day-before-sent`
/// (falling back to `~/.local/share`) - the same folder as the to-do file
/// (see `store::data_path`). `None` only when there's no home folder to find.
fn day_before_sent_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("void-watcher").join(DAY_BEFORE_SENT_FILE))
}

/// The last day the day-before reminder went out, as written down by
/// `set_day_before_sent`. `None` if it never has - or if the note is missing
/// or unreadable, which is treated the same: not sent yet.
pub fn day_before_sent() -> Option<Date> {
    let note = std::fs::read_to_string(day_before_sent_path()?).ok()?;
    note.trim().parse().ok()
}

/// Write down that the day-before reminder went out on `day`. Best effort,
/// like every other write in this file: if it fails, the worst outcome is the
/// same reminder again after a restart. The folder is made first in case this
/// is the very first thing written to it (no to-do has ever been saved).
pub fn set_day_before_sent(day: Date) {
    let Some(path) = day_before_sent_path() else {
        return;
    };
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(path, day.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// Settings with the day-before reminder switched on at `at` (minutes
    /// since midnight).
    fn day_before_at(at: u16) -> Settings {
        Settings {
            day_before_minute: Some(at),
            ..Settings::default()
        }
    }

    #[test]
    fn day_before_is_off_until_switched_on() {
        let settings = Settings::default();
        assert_eq!(settings.day_before_minute, None);
        // Off means off at every minute of the day, sent or not.
        let today = d("2026-12-08");
        assert!(!settings.day_before_due(0, None, today));
        assert!(!settings.day_before_due(18 * 60, None, today));
        assert!(!settings.day_before_due(1439, Some(d("2026-12-01")), today));
    }

    #[test]
    fn day_before_waits_for_its_time() {
        let settings = day_before_at(18 * 60);
        let today = d("2026-12-08");
        assert!(!settings.day_before_due(0, None, today));
        assert!(!settings.day_before_due(18 * 60 - 1, None, today));
        assert!(settings.day_before_due(18 * 60, None, today));
    }

    #[test]
    fn day_before_catches_up_later_the_same_day() {
        // Machine off at 6:00 PM, back on at 9:40 PM: still today's to send.
        let settings = day_before_at(18 * 60);
        let today = d("2026-12-08");
        assert!(settings.day_before_due(21 * 60 + 40, None, today));
        assert!(settings.day_before_due(1439, Some(d("2026-12-07")), today));
    }

    #[test]
    fn day_before_goes_out_once_a_day() {
        let settings = day_before_at(18 * 60);
        let today = d("2026-12-08");
        // Sent today: nothing more today, however late it gets...
        assert!(!settings.day_before_due(18 * 60, Some(today), today));
        assert!(!settings.day_before_due(1439, Some(today), today));
        // ...and moving the time later the same evening doesn't send a second.
        assert!(!day_before_at(22 * 60).day_before_due(22 * 60, Some(today), today));
    }

    #[test]
    fn day_before_skips_a_day_that_was_missed() {
        // Last sent on the 5th, machine off through the 6th and 7th. On the
        // morning of the 8th nothing goes out for the days that were missed -
        // the next one is the 8th's own, at its usual time.
        let settings = day_before_at(18 * 60);
        let sent = Some(d("2026-12-05"));
        let today = d("2026-12-08");
        assert!(!settings.day_before_due(8 * 60, sent, today));
        assert!(settings.day_before_due(18 * 60, sent, today));
    }
}