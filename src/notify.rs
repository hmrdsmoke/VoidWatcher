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

/// Show a reminder notification, and leave it up until the user closes it.
/// Fire-and-forget on its own thread: the D-Bus round-trip never blocks the
/// panel's UI, and a failure is logged, not propagated - a missed notification
/// shouldn't take the applet down.
pub fn send(summary: &str, body: &str) {
    let summary = summary.to_owned();
    let body = body.to_owned();
    std::thread::spawn(move || show(&summary, &body, true));
}

/// Show a notification on the calling thread and return once it's been
/// handed to the notification service. For the one-shot import process,
/// which exits right after and would otherwise race its own notification.
/// This one is a report, not a reminder, so it times out like any other.
pub fn send_and_wait(summary: &str, body: &str) {
    show(summary, body, false);
}

/// Hand one notification to the desktop's notification service. `stay` asks
/// the service never to time it out - an expire time of 0 in the freedesktop
/// notification spec, which is what `Timeout::Never` sends - so it sits on
/// screen until the user closes it. Without `stay` no expire time is asked
/// for and the service uses its own short default.
fn show(summary: &str, body: &str, stay: bool) {
    let mut notification = notify_rust::Notification::new();
    notification
        .appname("Void Watcher")
        .summary(summary)
        .body(body)
        .icon("com.github.hmrdsmoke.void-watcher");
    if stay {
        notification.timeout(notify_rust::Timeout::Never);
    }
    if let Err(e) = notification.show() {
        eprintln!("void-watcher: notification failed: {e}");
    }
}
