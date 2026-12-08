// GPL-3.0-or-later - see LICENSE file for full terms
// Copyright 2026 Michael Van Auker (HMRDSmoke)
// Do not remove these comments.
// VoidWatcher/src/notify.rs
// src/notify.rs
// Desktop notifications, sent from their own thread so nothing waits on D-Bus.
//
// A to-do reminder fires 30 minutes before its hour (see store::due_reminders).
// This module only knows how to *show* one - deciding what's due and marking it
// sent lives in the store and the app tick.
//
// A reminder stays on screen until it's dismissed. Left to itself the desktop
// shows a notification for a few seconds and takes it away again, which suits
// "your invite was imported" but not a reminder. The case that bites: a to-do
// that came due while the machine was off fires as soon as the panel starts at
// the next login - before anyone is looking, sometimes before the monitors
// have even woken up - so a popup that times out on its own is gone before it
// was ever seen. Asking the notification service not to time it out fixes
// that: it's still sitting there when you get to the desk. The import's own
// report (see `send_and_wait`) keeps the short default.
//
// The service also reads a notification's BODY as light HTML - bold, italic,
// links; "body-markup" in the freedesktop notification spec. That matters as
// soon as a body carries text somebody typed, which the day-before reminder
// and the import report both do: a "<" in a to-do is taken for the start of a
// tag, and COSMIC's service drops an unfinished tag together with everything
// after it. One to-do reading "keep it < 80" would cut the whole list short.
// So every body goes through `plain` on its way out (see there). The summary
// line isn't read as HTML and goes out exactly as given.
//
// A to-do's own reminder can be clicked (see `send_clickable`). Clicking a
// notification - the card itself, not its X - is the one way the desktop lets
// the sender act on it; the freedesktop spec calls it the notification's
// "default" action. COSMIC draws no buttons on a notification (late 2026), in
// the popup or in the panel's list, so that click is all there is to work
// with, and Void Watcher spends it on checking the to-do off. All this module
// does about a click is call back: it runs what the reminder was handed. What
// a click MEANS is the app's business (see app::fire_due_reminders).
//
// How a click gets back here. The service tells nobody in particular - it
// announces "notification 12 was clicked" on the session bus, and "12 was
// closed" the same way. So there is ONE listener (see `listen`): one thread,
// one connection to the bus, started the first time a clickable reminder goes
// out and kept for as long as the applet runs. Each clickable reminder leaves
// a slip in `WAITING` - the number the service gave it, and what to run - and
// the listener matches what it hears against the slips. A click runs the slip
// and throws it away; a close just throws it away.
//
// The notification library can do this waiting itself, one thread and one bus
// connection per notification, and it's not used for that on purpose. Its
// wait drops whatever arrives in the instant after another notification's
// news (tried here: of three clicked at once, one was lost), and if the bus
// fails under it, it panics - which in a release build of this applet is an
// abort (Cargo.toml: panic = "abort"): the whole applet goes down, clock and
// all. The listener below does neither. It reads one unbroken stream, and if
// the bus fails under it, it logs a line and stops - no more clicks until the
// next reminder starts it again, and nothing worse than that.
//
// One limit worth knowing. The slips live in memory, so they end with the
// applet: a reminder shown before the panel was restarted can still be
// clicked, but nobody knows what it was for any more, and the click only
// closes it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The name the freedesktop notification spec gives to "the notification
/// itself was clicked", as opposed to a button on it. Sending an action under
/// this name is what makes a notification clickable, and getting the name
/// back is the click.
const CLICK: &str = "default";

/// The notification service's name on the session bus. Its signals carry the
/// same text as their interface name, so this one constant is used for both.
const SERVICE: &str = "org.freedesktop.Notifications";

/// The bus itself, which is who announces that a name changed hands.
const BUS: &str = "org.freedesktop.DBus";

/// What runs when a reminder is clicked. Boxed because each reminder brings
/// its own, and `Send` because it's handed from the thread that showed the
/// notification to the listener's.
type OnClick = Box<dyn FnOnce() + Send>;

/// A slip for one reminder that's on screen and can still be clicked: the
/// number the notification service gave it, and what to run if it's clicked.
struct Waiting {
    id: u32,
    on_click: OnClick,
}

/// The slips. Reminders add to it from their own threads; the listener takes
/// from it. Never held for longer than a push or a search.
static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());

/// Whether the listener is running. Checked and set in one step, so two
/// reminders going out together can't start two of them.
static LISTENING: AtomicBool = AtomicBool::new(false);

/// Show a reminder notification, and leave it up until the user closes it.
/// Fire-and-forget on its own thread: the D-Bus round-trip never blocks the
/// panel's UI, and a failure is logged, not propagated - a missed notification
/// shouldn't take the applet down.
pub fn send(summary: &str, body: &str) {
    let summary = summary.to_owned();
    let body = body.to_owned();
    std::thread::spawn(move || {
        show(&summary, &body, true, false);
    });
}

/// Show a reminder that can be clicked, and leave it up until the user deals
/// with it. `on_click` runs - once, on the listener's thread - if the
/// notification is clicked. Closing it with its X is not a click, and neither
/// is anything else that takes it off the screen; then `on_click` is simply
/// dropped.
///
/// Same short-lived thread as `send`. The only extra work is making sure the
/// listener is up before there's anything to click, and leaving the slip.
pub fn send_clickable(summary: &str, body: &str, on_click: impl FnOnce() + Send + 'static) {
    let summary = summary.to_owned();
    let body = body.to_owned();
    std::thread::spawn(move || {
        start_listening();
        let Some(shown) = show(&summary, &body, true, true) else {
            return;
        };
        waiting().push(Waiting {
            id: shown.id(),
            on_click: Box::new(on_click),
        });
    });
}

/// The slips, locked. A poisoned lock (some thread panicked while holding it,
/// which only a debug build can even survive) is used as it stands: the list
/// is a plain `Vec`, and a half-finished push or remove can't leave it in a
/// state worth refusing to read.
fn waiting() -> std::sync::MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What the listener heard that matters to a reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    /// This notification was clicked.
    Clicked(u32),
    /// This notification is off the screen, by its X or any other way.
    Closed(u32),
    /// A different program is the notification service now. Every number the
    /// old one gave out means nothing to the new one - which starts counting
    /// again from 1, so an old number WILL come round again, on somebody
    /// else's notification.
    ServiceReplaced,
}

/// Settle the slips against one thing heard, and hand back what to run, if
/// anything. Only a click on a notification that left a slip runs something;
/// in every case the slips it concerns are gone afterwards, so nothing can
/// run twice and nothing piles up.
fn settle(waiting: &mut Vec<Waiting>, heard: Heard) -> Option<OnClick> {
    let (id, clicked) = match heard {
        Heard::Clicked(id) => (id, true),
        Heard::Closed(id) => (id, false),
        Heard::ServiceReplaced => {
            waiting.clear();
            return None;
        }
    };
    let slot = waiting.iter().position(|slip| slip.id == id)?;
    let slip = waiting.swap_remove(slot);
    clicked.then_some(slip.on_click)
}

/// Start the listener unless it's already running. Called before every
/// clickable reminder goes out; all but the first call find it running.
fn start_listening() {
    if LISTENING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = listen() {
            eprintln!("void-watcher: stopped listening for clicks on reminders: {e}");
        }
        // Only reached if the session bus went away or wouldn't have us. The
        // slips are for a listener that's gone; drop them, and let the next
        // clickable reminder try to start a new one.
        waiting().clear();
        LISTENING.store(false, Ordering::SeqCst);
    });
}

/// Listen on the session bus for what becomes of our reminders, for as long
/// as the bus is there. Returns only when it isn't.
///
/// Three kinds of news are asked for: the notification service saying a
/// notification was clicked (`ActionInvoked`), saying one was closed
/// (`NotificationClosed`), and the bus saying the service's name changed
/// hands (`NameOwnerChanged`). The first two are announced to everyone, about
/// every program's notifications, so nearly all of what's heard is for
/// somebody else - `settle` finds no slip for it and that's that.
fn listen() -> zbus::Result<()> {
    let bus = zbus::blocking::Connection::session()?;
    // Start reading before asking for anything, so nothing can arrive in
    // between and be missed. This one stream stays open for the whole loop.
    let messages = zbus::blocking::MessageIterator::from(&bus);

    let ask = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    ask.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(SERVICE)?
            .interface(SERVICE)?
            .build(),
    )?;
    ask.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(BUS)?
            .interface(BUS)?
            .member("NameOwnerChanged")?
            .add_arg(SERVICE)?
            .build(),
    )?;

    for message in messages {
        let message = message?;
        let Some(heard) = heard(&message) else {
            continue;
        };
        // Take the slip out under the lock, run it after letting go: what
        // runs is the app's, and has no business holding up a reminder that
        // is trying to leave its own slip.
        let on_click = settle(&mut waiting(), heard);
        if let Some(on_click) = on_click {
            on_click();
        }
    }
    Ok(())
}

/// Read one message off the bus as something `settle` understands, or `None`
/// for anything else - replies to our own two requests, the bus's greeting,
/// a click on a button we never sent.
fn heard(message: &zbus::Message) -> Option<Heard> {
    let header = message.header();
    if header.message_type() != zbus::message::Type::Signal {
        return None;
    }
    let interface = header.interface()?.as_str();
    let member = header.member()?.as_str();
    let body = message.body();
    match (interface, member) {
        (SERVICE, "ActionInvoked") => {
            let (id, action): (u32, String) = body.deserialize().ok()?;
            (action == CLICK).then_some(Heard::Clicked(id))
        }
        (SERVICE, "NotificationClosed") => {
            let (id, _reason): (u32, u32) = body.deserialize().ok()?;
            Some(Heard::Closed(id))
        }
        (BUS, "NameOwnerChanged") => {
            let (name, _old, _new): (String, String, String) = body.deserialize().ok()?;
            (name == SERVICE).then_some(Heard::ServiceReplaced)
        }
        _ => None,
    }
}

/// Show a notification on the calling thread and return once it's been
/// handed to the notification service. For the one-shot import process,
/// which exits right after and would otherwise race its own notification.
/// This one is a report, not a reminder, so it times out like any other.
pub fn send_and_wait(summary: &str, body: &str) {
    show(summary, body, false, false);
}

/// Hand one notification to the desktop's notification service. `stay` asks
/// the service never to time it out - an expire time of 0 in the freedesktop
/// notification spec, which is what `Timeout::Never` sends - so it sits on
/// screen until the user closes it. Without `stay` no expire time is asked
/// for and the service uses its own short default. `clickable` sends the
/// click action along (see `CLICK`); its label is for desktops that draw the
/// action as a button, which COSMIC doesn't.
///
/// Returns the library's handle on the notification once it's up - where
/// `send_clickable` reads the number the service gave it - or `None`, after
/// logging why, if it never got there.
fn show(
    summary: &str,
    body: &str,
    stay: bool,
    clickable: bool,
) -> Option<notify_rust::NotificationHandle> {
    let mut notification = notify_rust::Notification::new();
    notification
        .appname("Void Watcher")
        .summary(summary)
        .body(&plain(body))
        .icon("com.github.hmrdsmoke.void-watcher");
    if stay {
        notification.timeout(notify_rust::Timeout::Never);
    }
    if clickable {
        notification.action(CLICK, "Check off");
    }
    match notification.show() {
        Ok(shown) => Some(shown),
        Err(e) => {
            eprintln!("void-watcher: notification failed: {e}");
            None
        }
    }
}

/// A body with nothing left in it that the notification service would take
/// for HTML (see the note at the top of this file).
///
/// Only "<" needs dealing with - it's what opens a tag. It becomes "‹", which
/// reads the same at a glance and is ordinary text to the service. "&" and
/// ">" already come through as typed. The textbook fix, writing "&lt;", isn't
/// an option here: COSMIC's service doesn't turn those back into characters,
/// it shows them letter for letter.
fn plain(body: &str) -> String {
    body.replace('<', "‹")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_leaves_ordinary_text_alone() {
        let body = "• 7:30 AM - Bread & milk\n• 5 > 3";
        assert_eq!(plain(body), body);
    }

    #[test]
    fn plain_takes_the_tag_opener_out() {
        // Sent as typed, the service would show "• Keep it " and nothing more.
        assert_eq!(plain("• Keep it < 80\n• Next one"), "• Keep it ‹ 80\n• Next one");
        assert!(!plain("Email <someone@example.com> or <b>this</b>").contains('<'));
    }

    use std::sync::Arc;

    /// A slip for notification `id` whose click sets `ran`.
    fn slip(id: u32, ran: &Arc<AtomicBool>) -> Waiting {
        let ran = Arc::clone(ran);
        Waiting {
            id,
            on_click: Box::new(move || ran.store(true, Ordering::SeqCst)),
        }
    }

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn a_click_runs_its_own_slip_and_only_once() {
        let (seven, nine) = (flag(), flag());
        let mut waiting = vec![slip(7, &seven), slip(9, &nine)];

        let on_click = settle(&mut waiting, Heard::Clicked(9)).expect("9 left a slip");
        on_click();
        assert!(nine.load(Ordering::SeqCst));
        assert!(!seven.load(Ordering::SeqCst));
        // 7 is still on screen, still waiting.
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, 7);

        // The service follows a click with a close for the same number, and
        // nothing is left for either that or a second click to run.
        assert!(settle(&mut waiting, Heard::Closed(9)).is_none());
        assert!(settle(&mut waiting, Heard::Clicked(9)).is_none());
        assert_eq!(waiting.len(), 1);
    }

    #[test]
    fn a_close_drops_the_slip_without_running_it() {
        let seven = flag();
        let mut waiting = vec![slip(7, &seven)];
        assert!(settle(&mut waiting, Heard::Closed(7)).is_none());
        assert!(waiting.is_empty());
        assert!(!seven.load(Ordering::SeqCst));
        // And a click that somehow turns up afterwards finds nothing.
        assert!(settle(&mut waiting, Heard::Clicked(7)).is_none());
    }

    #[test]
    fn news_about_somebody_elses_notification_changes_nothing() {
        let seven = flag();
        let mut waiting = vec![slip(7, &seven)];
        assert!(settle(&mut waiting, Heard::Clicked(1234)).is_none());
        assert!(settle(&mut waiting, Heard::Closed(1234)).is_none());
        assert_eq!(waiting.len(), 1);
        assert!(!seven.load(Ordering::SeqCst));
    }

    #[test]
    fn a_replaced_service_voids_every_number_it_gave_out() {
        let (one, two) = (flag(), flag());
        let mut waiting = vec![slip(1, &one), slip(2, &two)];
        assert!(settle(&mut waiting, Heard::ServiceReplaced).is_none());
        assert!(waiting.is_empty());
        // The new service counts from 1 again. Its notification 1 belongs to
        // some other program, and a click on it must not tick our to-do.
        assert!(settle(&mut waiting, Heard::Clicked(1)).is_none());
        assert!(!one.load(Ordering::SeqCst) && !two.load(Ordering::SeqCst));
    }
}
