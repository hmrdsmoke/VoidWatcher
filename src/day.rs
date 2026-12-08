// GPL-3.0-or-later - see LICENSE file for full terms
// Copyright 2026 Michael Van Auker (HMRDSmoke)
// Do not remove these comments.
// VoidWatcher/src/day.rs
// src/day.rs
// The day view: the popup's second screen, one day's to-do list.
//
// Reached by right-clicking a day in the month grid. Layout, top to bottom:
// a header row ("To Do List" with a back button on the left), a text box to
// add an item, a picker (a -/+ time stepper, and under it a tap-to-advance
// repeat pill beside a -/+ "Ends" pill), an Add button, then the day's existing
// items as checkbox / text / time / glyphs / edit / delete rows. Builds widgets only -
// every edit goes back to the app as a message, which mutates the Store.
//
// Recurrence (v2): the picker gained a repeat pill (Once/Daily/Weekly/Yearly)
// that cycles on tap, matching the hand-built stepper style. Rows for recurring
// items show a small repeat glyph. Because a day now shows items that may be
// anchored on other days (expand-on-read), each row's Toggle/Delete carries its
// position in the expanded list; the app maps that back to the source entry.
//
// End dates and invites (v3): an "Ends" pill sits beside the repeat pill,
// greyed out until a repeat is chosen. Each plus adds one period of that
// repeat and the label reads the DATE it lands on ("Ends: Oct 2"), not a
// count, so you see the month and day the recurrence stops. Rows that came
// from a calendar invite (see ics.rs) show a small envelope glyph: that one
// follows the organizer's updates.
//
// Editing: every row has a pencil beside the trash. Pressing it loads that
// to-do back into the form at the top - text, time, repeat, end - the pencil
// lights up to show which row is being changed, and the Add button reads Save.
// Save changes the to-do in place; pressing the lit pencil again, or Back,
// drops the edit. A row that came from an invite edits its text and time
// only: its repeat and end belong to the organizer, so those two pills show
// what they are but don't respond.
//
// Day-before reminder: one more thing is built from a day's list besides the
// screen - the text of the "Tomorrow" notification (see `tomorrow_summary`).
// It lives here because it's the same list, put into words instead of rows,
// and it uses the same time label the rows do. When it goes out is not this
// module's business: that's the Settings screen and the app's tick.
//
// The line under the calendar: the same list put into words a second time -
// one row under the month grid that says what the highlighted day has on it
// (see `day_line`). The words are built here, next to the reminder's, so the
// two always read a day the same way; the row itself is drawn by the month
// screen in app.rs.

use std::sync::LazyLock;

use cosmic::cosmic_theme::Spacing;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{button, checkbox, column, container, icon, row, text, text_input};
use cosmic::Element;
use jiff::civil::Date;

use crate::store::{DayItem, Repeat, Store};

/// Stable id for the "add" box, so the app can focus it when the day opens.
pub static INPUT_ID: LazyLock<cosmic::widget::Id> =
    LazyLock::new(|| cosmic::widget::Id::new("void-watcher-day-input"));

/// What the day view emits. The app owns the Store and the draft text; this
/// module just names the user's intents.
#[derive(Debug, Clone)]
pub enum DayMessage {
    /// Return to the month grid.
    Back,
    /// The add-box text changed.
    Input(String),
    /// Step the hour up/down by one (wraps 23<->0). From None, starts a time.
    HourUp,
    HourDown,
    /// Step the minute up/down by 5 (wraps 55<->0). From None, starts a time.
    MinuteUp,
    MinuteDown,
    /// Clear the time back to None (no explicit time; uses the daily default).
    ClearTime,
    /// Advance the draft repeat rule (Once -> Daily -> Weekly -> Yearly -> Once).
    CycleRepeat,
    /// Push the draft's end date out by one period of its repeat, or pull it
    /// back one (down to no end). Ignored while the repeat is Once.
    EndsUp,
    EndsDown,
    /// Commit the current draft: as a new entry, or - while a row is being
    /// edited - as the new contents of that entry.
    Submit,
    /// Toggle the done flag for the occurrence at this row.
    Toggle(usize),
    /// Start editing the entry backing this row: load it into the form. On
    /// the row already being edited, drop the edit instead.
    Edit(usize),
    /// Delete the entry backing this row (whole series if it recurs).
    Delete(usize),
}

/// What the day view needs to know about an edit in progress. The app owns
/// the edit; this is just enough to draw it.
#[derive(Debug, Clone, Copy)]
pub struct Editing<'a> {
    /// Which entry is being edited, as the same pair a row carries
    /// (`DayItem::source_date` / `source_index`), so its row can be marked.
    pub source_date: &'a str,
    pub source_index: usize,
    /// The entry came from an invite, so its repeat and end date aren't ours
    /// to change: those two pills are drawn but don't respond.
    pub schedule_locked: bool,
}

/// Minutes a new time starts at when stepping up from `None`. 9:00 AM.
const START_MINUTE: u16 = 540;

/// Step the hour part of a time by `dir` (+1 or -1), keeping the minute part,
/// wrapping 23<->0. `None` starts a time at `START_MINUTE` (either direction),
/// so a first press gives you something to adjust rather than doing nothing.
pub fn step_hour(at: Option<u16>, dir: i32) -> Option<u16> {
    let Some(m) = at else {
        return Some(START_MINUTE);
    };
    let hour = (m / 60) as i32;
    let minute = m % 60;
    let hour = (hour + dir).rem_euclid(24) as u16;
    Some(hour * 60 + minute)
}

/// Step the minute part of a time by `dir` (+1 or -1) in 5-minute increments,
/// keeping the hour part, wrapping 55<->0. `None` starts a time at
/// `START_MINUTE`.
pub fn step_minute(at: Option<u16>, dir: i32) -> Option<u16> {
    let Some(m) = at else {
        return Some(START_MINUTE);
    };
    let hour = m / 60;
    let minute = (m % 60) as i32;
    // Round to the current 5-min slot, then step. rem_euclid keeps 0..=55.
    let slot = minute / 5;
    let slot = (slot + dir).rem_euclid(12);
    Some(hour * 60 + (slot as u16) * 5)
}

/// Human label for a time given as minutes since midnight, honoring the user's
/// 12/24-hour setting (`military`). `None` reads "None". 24-hour reads like
/// "13:30" / "00:00"; 12-hour reads like "1:30 PM" / "12:00 AM". Built via jiff
/// so it matches the panel clock; falls back to a zero-padded 24-hour "HH:MM"
/// only if the time can't be built.
pub fn time_label(at: Option<u16>, military: bool) -> String {
    match at {
        None => "None".to_owned(),
        Some(m) => {
            let hour = (m / 60) as i8;
            let minute = (m % 60) as i8;
            let fmt = if military { "%H:%M" } else { "%-I:%M %p" };
            match jiff::civil::Time::new(hour, minute, 0, 0) {
                Ok(t) => jiff::fmt::strtime::format(fmt, t)
                    .unwrap_or_else(|_| format!("{hour:02}:{minute:02}")),
                Err(_) => format!("{hour:02}:{minute:02}"),
            }
        }
    }
}

/// Label for the Ends pill: "Never", or the last day the recurrence applies,
/// as month and day - with the year only when it isn't this year (a yearly
/// repeat's end always is: "Sep 3, 2028").
pub fn end_label(end: Option<Date>, today: Date) -> String {
    match end {
        None => "Ends: Never".to_owned(),
        Some(date) => {
            let fmt = if date.year() == today.year() { "%b %-d" } else { "%b %-d, %Y" };
            let when = jiff::fmt::strtime::format(fmt, date).unwrap_or_else(|_| date.to_string());
            format!("Ends: {when}")
        }
    }
}

/// How many to-dos the day-before reminder lists by name before it gives up
/// and says "+ N more". A notification is a glance, not a page: past this the
/// card gets taller than anyone reads, and the full list is one right-click
/// away on the calendar.
const TOMORROW_SHOW: usize = 6;

/// The text of the day-before reminder: (title, body) for one notification
/// covering `items`, which is tomorrow's list exactly as `Store::day` gives
/// it. `None` when there's nothing left to do tomorrow - then no notification
/// goes out at all, rather than one that says "nothing".
///
/// Only unchecked to-dos count; something already ticked off for tomorrow
/// isn't news. The title carries the count ("Tomorrow: 3 to-dos") and the
/// body is one line per to-do, in the order the day will actually run: the
/// ones with a time first, earliest first, each led by its time, then the
/// ones without a time in the order they sit in the list.
pub fn tomorrow_summary(items: &[DayItem], military: bool) -> Option<(String, String)> {
    let open = open_in_day_order(items);
    if open.is_empty() {
        return None;
    }

    let title = match open.len() {
        1 => "Tomorrow: 1 to-do".to_owned(),
        count => format!("Tomorrow: {count} to-dos"),
    };

    let mut lines: Vec<String> = open
        .iter()
        .take(TOMORROW_SHOW)
        .map(|item| format!("• {}", glance_label(item, military)))
        .collect();
    if open.len() > TOMORROW_SHOW {
        lines.push(format!("+ {} more", open.len() - TOMORROW_SHOW));
    }

    Some((title, lines.join("\n")))
}

/// The to-dos in `items` that are still unchecked, in the order the day will
/// actually run: the ones with a time first, earliest first, then the ones
/// without a time in the order they sit in the list.
///
/// Everything that reads a day out at a glance goes through here - the
/// day-before reminder and the line under the calendar - so the two can never
/// disagree about what is left or what comes first.
fn open_in_day_order(items: &[DayItem]) -> Vec<&DayItem> {
    let mut open: Vec<&DayItem> = items.iter().filter(|item| !item.done).collect();
    // Timed before untimed, then by the clock. `false` sorts ahead of `true`,
    // so "has no time" goes last; the sort is stable, so the untimed ones (all
    // equal as far as this key goes) keep the order they were given in.
    open.sort_by_key(|item| (item.at_minute.is_none(), item.at_minute));
    open
}

/// One to-do the way a glance reads it: led by its time when it has one
/// ("7:30 AM - Oil change"), on its own when it doesn't ("Trash out").
fn glance_label(item: &DayItem, military: bool) -> String {
    match item.at_minute {
        Some(_) => format!("{} - {}", time_label(item.at_minute, military), item.text),
        None => item.text.clone(),
    }
}

/// What the line under the month grid says about one day (see `day_line`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayLine {
    /// The words on the line.
    pub text: String,
    /// Nothing is left to do that day - it is empty, or everything on it is
    /// checked off - so the view draws the line dimmed rather than letting it
    /// call for attention.
    pub quiet: bool,
}

/// The line under the month grid: what one day has on it. `items` is that
/// day's list exactly as `Store::day` gives it.
///
/// It is one row and stays one row, so it leads with what matters most and
/// lets the popup's edge cut off whatever doesn't fit (the view ends a cut
/// line with "…"; the whole list is one right-click on the day away):
///
/// - nothing on the day: "No to-dos";
/// - everything checked off: "1 to-do, checked off" / "3 to-dos, all checked
///   off" - which is also what explains a day that still shows its dot;
/// - one left: the to-do itself, led by its time if it has one;
/// - several left: how many, then each in turn. The count goes first because
///   it is the part that has to survive when the names don't all fit.
///
/// Only unchecked to-dos are named, in the same order the day-before reminder
/// lists them (see `open_in_day_order`).
pub fn day_line(items: &[DayItem], military: bool) -> DayLine {
    if items.is_empty() {
        return DayLine {
            text: "No to-dos".to_owned(),
            quiet: true,
        };
    }

    let open: Vec<String> = open_in_day_order(items)
        .into_iter()
        .map(|item| on_one_row(&glance_label(item, military)))
        .collect();

    match open.as_slice() {
        [] => DayLine {
            text: match items.len() {
                1 => "1 to-do, checked off".to_owned(),
                count => format!("{count} to-dos, all checked off"),
            },
            quiet: true,
        },
        [only] => DayLine {
            text: only.clone(),
            quiet: false,
        },
        several => DayLine {
            text: format!("{} to-dos: {}", several.len(), several.join(" · ")),
            quiet: false,
        },
    }
}

/// `text` with every run of whitespace - a line break included - squeezed down
/// to one space. A to-do typed into the day view is always a single line, but
/// one that came out of a calendar invite can carry a line break in its title,
/// and the line under the calendar has exactly one row to give it.
fn on_one_row(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Build the day view for `date`, reading entries from `store` and showing
/// `draft` in the add box with `draft_minute` in the time picker,
/// `draft_repeat` in the repeat pill and `draft_end` in the Ends pill.
/// `today` decides whether the end date needs its year spelled out.
/// `editing` is `Some` while one of the rows is being changed: the form then
/// holds that to-do instead of a new one (see `Editing`).
pub fn view<'a>(
    date: Date,
    today: Date,
    store: &'a Store,
    draft: &'a str,
    draft_minute: Option<u16>,
    draft_repeat: Repeat,
    draft_end: Option<Date>,
    editing: Option<Editing<'a>>,
    military: bool,
    spacing: Spacing,
) -> Element<'a, DayMessage> {
    // An invite's repeat and end are the organizer's (see `Editing`).
    let schedule_locked = editing.is_some_and(|edit| edit.schedule_locked);

    // Header row: back button on the left, "To Do List" centered. Both side
    // slots are the SAME fixed width so the centered title sits dead center in
    // the popup; the back button is centered within its slot.
    let back = button::icon(icon::from_name("go-previous-symbolic").size(16))
        .on_press(DayMessage::Back);
    let side = 44.0;
    let header = row::with_capacity(3)
        .push(container(back).width(Length::Fixed(side)))
        .push(
            container(text("To Do List").size(20))
                .width(Length::Fill)
                .center_x(Length::Fill),
        )
        .push(cosmic::widget::space::horizontal().width(Length::Fixed(side)))
        .align_y(Alignment::Center);

    // Add box.
    let input = text_input("Add a to-do...", draft)
        .id(INPUT_ID.clone())
        .on_input(DayMessage::Input)
        .on_submit(|_| DayMessage::Submit)
        .width(Length::Fill);

    // Time picker, styled as one compact control inside a bordered pill: an
    // hour stepper and a minute stepper (each a -/value/+ group) with a clear
    // button, centered in the row. The value shows "None" until a step sets a
    // time; the fixed value width keeps the pill from jumping as it changes.
    let hour_minus = button::icon(icon::from_name("list-remove-symbolic").size(14))
        .on_press(DayMessage::HourDown);
    let hour_plus = button::icon(icon::from_name("list-add-symbolic").size(14))
        .on_press(DayMessage::HourUp);
    let minute_minus = button::icon(icon::from_name("list-remove-symbolic").size(14))
        .on_press(DayMessage::MinuteDown);
    let minute_plus = button::icon(icon::from_name("list-add-symbolic").size(14))
        .on_press(DayMessage::MinuteUp);
    let clear = button::icon(icon::from_name("edit-clear-symbolic").size(14))
        .on_press(DayMessage::ClearTime);

    // The two steppers share one value label (the whole time reads together, so
    // "None" and "2:30 PM" both make sense) flanked by hour controls on the
    // left and minute controls on the right.
    let stepper_inner = row::with_capacity(6)
        .push(hour_minus)
        .push(hour_plus)
        .push(
            container(text(time_label(draft_minute, military)).size(14))
                .width(Length::Fixed(84.0))
                .center_x(Length::Fixed(84.0)),
        )
        .push(minute_minus)
        .push(minute_plus)
        .push(clear)
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center);
    let stepper_pill = container(stepper_inner)
        .padding([2, 6])
        .class(cosmic::style::Container::custom(|t| {
            let cosmic = t.cosmic();
            cosmic::iced::widget::container::Style {
                border: cosmic::iced::Border {
                    radius: cosmic.corner_radii.radius_m.into(),
                    width: 1.0,
                    color: cosmic.palette.neutral_5.into(),
                },
                ..Default::default()
            }
        }));

    // Repeat pill: a single tap-to-advance control cycling Once/Daily/Weekly/
    // Yearly, styled to match the time pill. A leading repeat glyph makes its
    // purpose read at a glance; the fixed label width keeps it from resizing as
    // the word changes. The whole pill is one button so tapping anywhere on it
    // advances.
    //
    // While an invite's row is being edited the pill is locked: it shows the
    // invite's rule in muted text and takes no presses, the same greyed-not-
    // hidden treatment the Ends pill gets.
    let repeat_text = text(draft_repeat.label()).size(14).class(if schedule_locked {
        cosmic::style::Text::Custom(|t| cosmic::iced::widget::text::Style {
            color: Some(t.cosmic().palette.neutral_6.into()),
            ..Default::default()
        })
    } else {
        cosmic::style::Text::Default
    });
    let repeat_inner = row::with_capacity(2)
        .push(icon::from_name("media-playlist-repeat-symbolic").size(14))
        .push(
            container(repeat_text)
                .width(Length::Fixed(56.0))
                .center_x(Length::Fixed(56.0)),
        )
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center);
    let mut repeat_pill = button::custom(container(repeat_inner).padding([2, 6]))
        .padding(0)
        .class(repeat_pill_class());
    if !schedule_locked {
        repeat_pill = repeat_pill.on_press(DayMessage::CycleRepeat);
    }

    // Ends pill: a -/+ stepper in the same bordered pill as the time stepper.
    // Greyed out - no presses, muted label - until a repeat is chosen, rather
    // than hidden, so nothing jumps when a repeat is picked and the option is
    // visible before it's usable. Each plus adds one period of the repeat; the
    // label is the date that lands on. Minus is dead at "Never" - nothing to
    // pull back to. The fixed label width keeps the pill from resizing as the
    // date changes. Locked along with the repeat pill while an invite's row is
    // being edited.
    let ends_enabled = draft_repeat != Repeat::None && !schedule_locked;
    let mut ends_minus = button::icon(icon::from_name("list-remove-symbolic").size(14));
    let mut ends_plus = button::icon(icon::from_name("list-add-symbolic").size(14));
    if ends_enabled {
        ends_plus = ends_plus.on_press(DayMessage::EndsUp);
        if draft_end.is_some() {
            ends_minus = ends_minus.on_press(DayMessage::EndsDown);
        }
    }
    let ends_text = text(end_label(draft_end, today)).size(14).class(if ends_enabled {
        cosmic::style::Text::Default
    } else {
        cosmic::style::Text::Custom(|t| cosmic::iced::widget::text::Style {
            color: Some(t.cosmic().palette.neutral_6.into()),
            ..Default::default()
        })
    });
    let ends_inner = row::with_capacity(3)
        .push(ends_minus)
        .push(
            container(ends_text)
                .width(Length::Fixed(118.0))
                .center_x(Length::Fixed(118.0)),
        )
        .push(ends_plus)
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center);
    let ends_pill = container(ends_inner)
        .padding([2, 6])
        .class(cosmic::style::Container::custom(|t| {
            let cosmic = t.cosmic();
            cosmic::iced::widget::container::Style {
                border: cosmic::iced::Border {
                    radius: cosmic.corner_radii.radius_m.into(),
                    width: 1.0,
                    color: cosmic.palette.neutral_5.into(),
                },
                ..Default::default()
            }
        }));

    // Picker: time stepper on top; under it the repeat pill and the Ends pill
    // side by side. The stepper and a pill together overflow the popup's fixed
    // width (POPUP_WIDTH is pinned to the calendar grid), but the two small
    // pills fit one row with room to spare, and the pair reads as one control:
    // how often, and until when.
    let pills = row::with_capacity(2)
        .push(repeat_pill)
        .push(ends_pill)
        .spacing(spacing.space_xs)
        .align_y(Alignment::Center);
    let picker_inner = column::with_capacity(2)
        .push(stepper_pill)
        .push(pills)
        .spacing(spacing.space_xs)
        .align_x(Alignment::Center);
    let picker = container(picker_inner)
        .width(Length::Fill)
        .center_x(Length::Fill);

    // Add button.
    // Add button: the primary action, so a filled "suggested" (accent) button
    // rather than flat text. Reads clearly as the thing to press. While a row
    // is being edited it reads "Save" - same button, same press, but it writes
    // the form back over that to-do instead of adding a new one.
    let add_button = button::suggested(if editing.is_some() { "Save" } else { "Add" })
        .on_press(DayMessage::Submit)
        .width(Length::Fill);

    // The existing items, one row each. `day()` expands recurrence, so this
    // mixes items anchored here with recurring items landing here; each row's
    // index is its position in this expanded list, which is what Toggle/Edit/
    // Delete carry back (the app maps index -> source entry). The row being
    // edited is found the other way round: by the source entry the edit names.
    let items = store.day(date);
    let mut list = column::with_capacity(items.len().max(1)).spacing(spacing.space_xxs);
    if items.is_empty() {
        list = list.push(
            text("Nothing yet.")
                .size(13)
                .class(cosmic::style::Text::Custom(|t| {
                    cosmic::iced::widget::text::Style {
                        color: Some(t.cosmic().palette.neutral_6.into()),
                        ..Default::default()
                    }
                })),
        );
    } else {
        for (index, item) in items.into_iter().enumerate() {
            let being_edited = editing.is_some_and(|edit| {
                edit.source_date == item.source_date && edit.source_index == item.source_index
            });
            list = list.push(entry_row(
                index,
                item.text,
                item.done,
                item.at_minute,
                item.repeat,
                item.imported,
                being_edited,
                military,
                spacing,
            ));
        }
    }

    column::with_capacity(5)
        .push(header)
        .push(input)
        .push(picker)
        .push(add_button)
        .push(list)
        .spacing(spacing.space_s)
        .width(Length::Fill)
        .into()
}

/// Styling for the repeat pill button: a bordered pill that mirrors the time
/// stepper's look, with a subtle neutral wash on hover/press so it reads as
/// tappable. Non-capturing closures - the theme is queried inside each.
fn repeat_pill_class() -> cosmic::theme::Button {
    cosmic::theme::Button::Custom {
        active: Box::new(|_selected, t| {
            let cosmic = t.cosmic();
            cosmic::widget::button::Style {
                border_radius: cosmic.corner_radii.radius_m.into(),
                border_width: 1.0,
                border_color: cosmic.palette.neutral_5.into(),
                ..Default::default()
            }
        }),
        hovered: Box::new(|_selected, t| {
            let cosmic = t.cosmic();
            let bg = cosmic::iced::Color::from(cosmic.palette.neutral_4);
            let bg = cosmic::iced::Color { a: 0.35, ..bg };
            cosmic::widget::button::Style {
                background: Some(cosmic::iced::Background::Color(bg)),
                border_radius: cosmic.corner_radii.radius_m.into(),
                border_width: 1.0,
                border_color: cosmic.palette.neutral_5.into(),
                ..Default::default()
            }
        }),
        pressed: Box::new(|_selected, t| {
            let cosmic = t.cosmic();
            let bg = cosmic::iced::Color::from(cosmic.palette.neutral_5);
            let bg = cosmic::iced::Color { a: 0.45, ..bg };
            cosmic::widget::button::Style {
                background: Some(cosmic::iced::Background::Color(bg)),
                border_radius: cosmic.corner_radii.radius_m.into(),
                border_width: 1.0,
                border_color: cosmic.palette.neutral_5.into(),
                ..Default::default()
            }
        }),
        // Disabled = locked while an invite's row is being edited. It keeps
        // its outline so it still reads as the same pill, just not a live one.
        disabled: Box::new(|t| {
            let cosmic = t.cosmic();
            cosmic::widget::button::Style {
                border_radius: cosmic.corner_radii.radius_m.into(),
                border_width: 1.0,
                border_color: cosmic.palette.neutral_5.into(),
                ..Default::default()
            }
        }),
    }
}

/// One entry row: checkbox toggles done, text (with its hour label if any),
/// an optional repeat glyph for recurring items, an optional envelope glyph
/// for items that came from an invite, pencil edits, trash deletes.
/// `being_edited` lights the pencil on the row the form is currently changing.
fn entry_row<'a>(
    index: usize,
    label: String,
    done: bool,
    at_minute: Option<u16>,
    repeat: Repeat,
    imported: bool,
    being_edited: bool,
    military: bool,
    spacing: Spacing,
) -> Element<'a, DayMessage> {
    let check = checkbox(done).on_toggle(move |_| DayMessage::Toggle(index));

    let text_widget = text(label).width(Length::Fill).class(if done {
        cosmic::style::Text::Custom(|t| cosmic::iced::widget::text::Style {
            color: Some(t.cosmic().palette.neutral_6.into()),
            ..Default::default()
        })
    } else {
        cosmic::style::Text::Default
    });

    // Pencil: load this to-do back into the form above so it can be changed.
    // It sits lit ("selected") while this is the row being edited, and
    // pressing it in that state drops the edit - the app decides which.
    let edit = button::icon(icon::from_name("edit-symbolic").size(16))
        .selected(being_edited)
        .on_press(DayMessage::Edit(index));

    let delete = button::icon(icon::from_name("user-trash-symbolic").size(16))
        .on_press(DayMessage::Delete(index));

    let mut r = row::with_capacity(7).push(check).push(text_widget);

    if at_minute.is_some() {
        r = r.push(
            text(time_label(at_minute, military))
                .size(12)
                .class(cosmic::style::Text::Custom(|t| {
                    cosmic::iced::widget::text::Style {
                        color: Some(t.cosmic().palette.neutral_6.into()),
                        ..Default::default()
                    }
                })),
        );
    }

    // Small repeat glyph for recurring items, so a filled/greyed row still
    // reads as "this one comes back". Muted to sit quietly next to the time.
    if repeat != Repeat::None {
        r = r.push(
            container(icon::from_name("media-playlist-repeat-symbolic").size(12))
                .padding([0, spacing.space_xxxs as u16]),
        );
    }

    // Small envelope for items that came from a calendar invite: this row
    // follows the organizer - an update moves it, a cancellation removes it.
    if imported {
        r = r.push(
            container(icon::from_name("mail-unread-symbolic").size(12))
                .padding([0, spacing.space_xxxs as u16]),
        );
    }

    r.push(edit)
        .push(delete)
        .spacing(spacing.space_xxs)
        .align_y(Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One of tomorrow's to-dos, the way the store hands it over.
    fn item(text: &str, at_minute: Option<u16>, done: bool) -> DayItem {
        DayItem {
            text: text.to_owned(),
            done,
            at_minute,
            repeat: Repeat::None,
            imported: false,
            until: None,
            source_date: "2026-12-09".to_owned(),
            source_index: 0,
        }
    }

    #[test]
    fn tomorrow_summary_is_none_when_nothing_is_left() {
        assert_eq!(tomorrow_summary(&[], false), None);
        let all_done = [
            item("Oil change", Some(7 * 60 + 30), true),
            item("Trash out", None, true),
        ];
        assert_eq!(tomorrow_summary(&all_done, false), None);
    }

    #[test]
    fn tomorrow_summary_names_a_single_to_do() {
        let items = [item("Oil change", None, false)];
        let (title, body) = tomorrow_summary(&items, false).unwrap();
        assert_eq!(title, "Tomorrow: 1 to-do");
        assert_eq!(body, "• Oil change");
    }

    #[test]
    fn tomorrow_summary_runs_in_clock_order_with_untimed_last() {
        let items = [
            item("Trash out", None, false),
            item("Pick up parts", Some(14 * 60), false),
            item("Call the shop", None, false),
            item("Oil change", Some(7 * 60 + 30), false),
        ];
        let (title, body) = tomorrow_summary(&items, false).unwrap();
        assert_eq!(title, "Tomorrow: 4 to-dos");
        assert_eq!(
            body,
            "• 7:30 AM - Oil change\n• 2:00 PM - Pick up parts\n• Trash out\n• Call the shop"
        );
    }

    #[test]
    fn tomorrow_summary_leaves_out_what_is_already_done() {
        // Ticked off ahead of time: not listed, and not counted either.
        let items = [
            item("Oil change", Some(7 * 60 + 30), true),
            item("Pick up parts", Some(14 * 60), false),
        ];
        let (title, body) = tomorrow_summary(&items, true).unwrap();
        assert_eq!(title, "Tomorrow: 1 to-do");
        // `true` = 24-hour clock, same switch the rows follow.
        assert_eq!(body, "• 14:00 - Pick up parts");
    }

    #[test]
    fn tomorrow_summary_stops_listing_after_the_cap() {
        let total = TOMORROW_SHOW + 3;
        let items: Vec<DayItem> = (1..=total)
            .map(|n| item(&format!("Job {n}"), None, false))
            .collect();
        let (title, body) = tomorrow_summary(&items, false).unwrap();
        // The title still counts all of them...
        assert_eq!(title, format!("Tomorrow: {total} to-dos"));
        // ...the body names the first few and says how many it left off.
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), TOMORROW_SHOW + 1);
        assert_eq!(lines[0], "• Job 1");
        assert_eq!(lines[TOMORROW_SHOW], "+ 3 more");
    }

    #[test]
    fn day_line_says_so_when_the_day_is_empty() {
        let line = day_line(&[], false);
        assert_eq!(line.text, "No to-dos");
        assert!(line.quiet);
    }

    #[test]
    fn day_line_shows_a_single_to_do_as_itself() {
        // No count in front of one to-do: the line is just the to-do.
        let untimed = day_line(&[item("Oil change", None, false)], false);
        assert_eq!(untimed.text, "Oil change");
        assert!(!untimed.quiet);

        let timed = [item("Oil change", Some(7 * 60 + 30), false)];
        assert_eq!(day_line(&timed, false).text, "7:30 AM - Oil change");
        // `true` = 24-hour clock, same switch the rows follow.
        assert_eq!(day_line(&timed, true).text, "07:30 - Oil change");
    }

    #[test]
    fn day_line_counts_several_and_runs_them_in_clock_order() {
        let items = [
            item("Trash out", None, false),
            item("Pick up parts", Some(14 * 60), false),
            item("Oil change", Some(7 * 60 + 30), false),
        ];
        let line = day_line(&items, false);
        assert_eq!(
            line.text,
            "3 to-dos: 7:30 AM - Oil change · 2:00 PM - Pick up parts · Trash out"
        );
        assert!(!line.quiet);
    }

    #[test]
    fn day_line_leaves_out_what_is_already_done() {
        // One of the two is ticked, so only the other is "what you have" -
        // and being the only one left, it needs no count.
        let items = [
            item("Oil change", Some(7 * 60 + 30), true),
            item("Trash out", None, false),
        ];
        let line = day_line(&items, false);
        assert_eq!(line.text, "Trash out");
        assert!(!line.quiet);
    }

    #[test]
    fn day_line_goes_quiet_when_everything_is_checked_off() {
        let one = day_line(&[item("Oil change", None, true)], false);
        assert_eq!(one.text, "1 to-do, checked off");
        assert!(one.quiet);

        let three = [
            item("Oil change", Some(7 * 60 + 30), true),
            item("Trash out", None, true),
            item("Call the shop", None, true),
        ];
        let line = day_line(&three, false);
        assert_eq!(line.text, "3 to-dos, all checked off");
        assert!(line.quiet);
    }

    #[test]
    fn day_line_keeps_a_title_with_a_line_break_on_one_row() {
        // An invite's title can carry a line break; the line has one row.
        let items = [item("Budget review\nRoom 4", Some(9 * 60), false)];
        assert_eq!(day_line(&items, false).text, "9:00 AM - Budget review Room 4");
    }
}