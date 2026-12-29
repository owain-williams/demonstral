//! A recording laid out in its own time: what happened when, where nothing did, and how to go
//! through it for review. Never changes what was recorded, and acts on nothing.

use demonstral_model::EventId;

use crate::{Event, Gap, Incomplete, IncompleteCause, Lifecycle, PauseReason, gaps};

/// The shortest time without an interaction that is shown as idle.
pub const IDLE_MS: u64 = 5000;

/// How much of a quiet stretch is still played when those are skipped. Otherwise the step before
/// it would be gone before anyone could see it.
const KEPT_MS: u64 = 1000;

/// Something at a time in the recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub start_ms: u64,
    /// The same as the start for something that has only one time.
    pub end_ms: u64,
    pub kind: ItemKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Event(EventId),
    /// Recording went on, and no interaction was recorded for at least `IDLE_MS`.
    Idle,
    Pause(PauseReason),
    /// Something may have been missed.
    Incomplete(IncompleteCause),
}

impl Item {
    fn is_event(&self) -> bool {
        matches!(self.kind, ItemKind::Event(_))
    }

    /// Whether nothing is to be seen in it.
    fn is_quiet(&self) -> bool {
        matches!(self.kind, ItemKind::Idle | ItemKind::Pause(_))
    }

    /// An end belongs to what comes next, unless there is nothing but the end.
    pub fn contains(&self, ms: u64) -> bool {
        self.start_ms == ms || (self.start_ms..self.end_ms).contains(&ms)
    }
}

/// A moment in the recording, and what it is about there. Several things can be at the same time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub ms: u64,
    /// Index of the item. `None` before anything happened.
    pub item: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timeline {
    /// By when they started, whatever the order in which they were saved. Of those that started
    /// together, events come first.
    items: Vec<Item>,
    end_ms: u64,
}

impl Timeline {
    pub fn new(lifecycle: &[Lifecycle], events: &[Event], incomplete: &[Incomplete]) -> Self {
        let last_image = |event: &Event| {
            let after = event.action.interaction()?.after;
            Some(after.screenshot()?.taken_until_ms)
        };
        // If the recording was interrupted, this is as far as it is known to have gone.
        let known = events
            .iter()
            .flat_map(|event| [event.action.end_ms(), last_image(event), Some(event.at_ms)])
            .flatten()
            .chain(lifecycle.iter().map(|entry| entry.at_ms))
            .chain(incomplete.iter().map(|part| part.end_ms));
        let end_ms = known.max().unwrap_or(0);

        let events = events.iter().map(|event| Item {
            start_ms: event.at_ms,
            end_ms: event.action.end_ms().unwrap_or(0).max(event.at_ms),
            kind: ItemKind::Event(event.id),
        });
        let pauses = gaps(lifecycle).into_iter().map(|gap: Gap| Item {
            start_ms: gap.start_ms,
            end_ms: gap.end_ms.unwrap_or(end_ms),
            kind: ItemKind::Pause(gap.reason),
        });
        let incomplete = incomplete.iter().map(|part| Item {
            start_ms: part.start_ms,
            end_ms: part.end_ms,
            kind: ItemKind::Incomplete(part.cause),
        });
        let mut items: Vec<_> = events.chain(pauses).chain(incomplete).collect();
        items.sort_by_key(|item| item.start_ms);

        // Only where it is known that nothing else was going on.
        let mut idle = Vec::new();
        let mut quiet_since = lifecycle.first().map_or(0, |entry| entry.at_ms);
        let end = [(end_ms, end_ms)];
        for (start, end) in items
            .iter()
            .map(|item| (item.start_ms, item.end_ms))
            .chain(end)
        {
            if start.saturating_sub(quiet_since) >= IDLE_MS {
                idle.push(Item {
                    start_ms: quiet_since,
                    end_ms: start,
                    kind: ItemKind::Idle,
                });
            }
            quiet_since = quiet_since.max(end);
        }
        items.extend(idle);
        items.sort_by_key(|item| {
            let id = match item.kind {
                ItemKind::Event(id) => Some(id),
                _ => None,
            };
            (item.start_ms, id.is_none(), id)
        });
        Self { items, end_ms }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn end_ms(&self) -> u64 {
        self.end_ms
    }

    pub fn has_events(&self) -> bool {
        self.items.iter().any(Item::is_event)
    }

    /// What a time is about: an event that starts just then, or else whatever began last of the
    /// stretches it is in and the events before it.
    pub fn at(&self, ms: u64) -> Position {
        let ms = ms.min(self.end_ms);
        let started = self.items.partition_point(|item| item.start_ms <= ms);
        let started = || self.items[..started].iter().enumerate().rev();
        let item = started()
            .find(|(_, item)| item.is_event() && item.start_ms == ms)
            .or_else(|| started().find(|(_, item)| item.is_event() || item.contains(ms)))
            .map(|(index, _)| index);
        Position { ms, item }
    }

    /// The start of an item.
    pub fn start_of(&self, index: usize) -> Position {
        Position {
            ms: self.items[index].start_ms,
            item: Some(index),
        }
    }

    /// `None` if the event is not in the recording any more.
    pub fn start_of_event(&self, id: EventId) -> Option<Position> {
        let is_it = |item: &Item| item.kind == ItemKind::Event(id);
        Some(self.start_of(self.items.iter().position(is_it)?))
    }

    /// Whether an item begins after a position. Of those that start just then, the ones that come
    /// after the one it is about. An item can also begin within the stretch it is about.
    fn is_later(&self, index: usize, than: Position) -> bool {
        let start_ms = self.items[index].start_ms;
        let follows = |item: usize| self.items[item].start_ms == start_ms && index > item;
        start_ms > than.ms || (start_ms == than.ms && than.item.is_none_or(follows))
    }

    /// The last event that had begun by then.
    pub fn event_at(&self, position: Position) -> Option<EventId> {
        let items = self.items.iter().enumerate().rev();
        items
            .filter(|(index, _)| !self.is_later(*index, position))
            .find_map(|(_, item)| match item.kind {
                ItemKind::Event(id) => Some(id),
                _ => None,
            })
    }

    pub fn first_event(&self) -> Option<EventId> {
        self.items.iter().find_map(|item| match item.kind {
            ItemKind::Event(id) => Some(id),
            _ => None,
        })
    }

    /// The start of the next item, or the end.
    pub fn next(&self, from: Position) -> Position {
        let next = (0..self.items.len()).find(|index| self.is_later(*index, from));
        next.map_or_else(|| self.end(), |next| self.start_of(next))
    }

    /// The start of the last item that began before the position.
    pub fn previous(&self, from: Position) -> Position {
        let is_earlier = |index: &usize| {
            let start_ms = self.items[*index].start_ms;
            let is_before_item = from.item.is_some_and(|item| *index < item);
            start_ms < from.ms || (start_ms == from.ms && is_before_item)
        };
        let previous = (0..self.items.len()).rev().find(is_earlier);
        previous.map_or_else(Position::default, |previous| self.start_of(previous))
    }

    pub fn end(&self) -> Position {
        self.at(self.end_ms)
    }

    /// Goes on by `budget` milliseconds of the recording, but never past the start of the next
    /// event, so that each is shown in the order it happened. Also returns what is left of the
    /// budget. With `skips_quiet`, going from soon after the start of an idle stretch or a pause
    /// to its end takes nothing.
    pub fn play(&self, from: Position, budget: f64, skips_quiet: bool) -> (Position, f64) {
        let next = (0..self.items.len())
            .find(|index| self.items[*index].is_event() && self.is_later(*index, from));
        let stop = next.map_or(self.end_ms, |next| self.items[next].start_ms);
        let (mut ms, mut left) = (from.ms, budget);
        let quiet = || {
            let quiet = self.items.iter().filter(|item| item.is_quiet());
            quiet.filter(|_| skips_quiet)
        };
        while ms < stop {
            let skipped = quiet().find(|item| (item.start_ms + KEPT_MS..item.end_ms).contains(&ms));
            if let Some(skipped) = skipped {
                ms = skipped.end_ms.min(stop);
                continue;
            }
            let skips = quiet().map(|item| item.start_ms + KEPT_MS);
            let until = skips.filter(|skip| *skip > ms).fold(stop, u64::min);
            let by = (until - ms).min(left as u64);
            if by == 0 {
                break;
            }
            ms += by;
            left -= by as f64;
        }
        let position = match next {
            Some(next) if ms >= stop => self.start_of(next),
            _ => self.at(ms),
        };
        (position, left)
    }

    /// Whether playing from there would show nothing more.
    pub fn is_over(&self, position: Position) -> bool {
        // Several events can be at the very end.
        let is_later =
            |index: usize| self.items[index].is_event() && self.is_later(index, position);
        position.ms >= self.end_ms && !(0..self.items.len()).any(is_later)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Action, Change, Extent, Image, Interaction, NoImage, Point, Scroll, SecureFieldCheck,
        SuspendReason, Target, WindowContext,
    };

    fn event(id: u64, at_ms: u64) -> Event {
        Event {
            id: EventId(id),
            at_ms,
            action: Action::Checkpoint { label: None },
            evidence: Vec::new(),
            redacted: Vec::new(),
        }
    }

    fn scroll(id: u64, at_ms: u64, end_ms: u64) -> Event {
        let none = Image::Unavailable(NoImage::NotInTime);
        let action = Action::Scroll(Box::new(Scroll {
            on: Interaction {
                window: WindowContext {
                    app: None,
                    title: None,
                    number: 1,
                },
                target: Target::Fallback {
                    at: Point { x: 0., y: 0. },
                    secure_field_check: SecureFieldCheck::Unavailable,
                },
                before: none,
                after: none,
            },
            end_ms,
            extent: Extent::new(0., 10.),
            cut_short: None,
        }));
        Event {
            action,
            ..event(id, at_ms)
        }
    }

    fn changes(changes: &[(u64, Change)]) -> Vec<Lifecycle> {
        let entry = |(at_ms, change)| Lifecycle { at_ms, change };
        changes.iter().copied().map(entry).collect()
    }

    fn stretches(timeline: &Timeline) -> Vec<(ItemKind, u64, u64)> {
        let items = timeline.items().iter().filter(|item| !item.is_event());
        items
            .map(|item| (item.kind, item.start_ms, item.end_ms))
            .collect()
    }

    const MANUAL: PauseReason = PauseReason::Manual;

    /// Clicks at 1 and 21 seconds, a pause from 22 to 40, a scroll from 41 to 43, stop at 50.
    fn recording() -> Timeline {
        let lifecycle = changes(&[
            (0, Change::Started),
            (22_000, Change::Paused(MANUAL)),
            (40_000, Change::Resumed),
            (50_000, Change::Stopped),
        ]);
        let events = [event(1, 1000), event(2, 21_000), scroll(3, 41_000, 43_000)];
        Timeline::new(&lifecycle, &events, &[])
    }

    #[test]
    fn five_seconds_without_an_interaction_are_idle_and_pauses_are_not() {
        assert_eq!(
            stretches(&recording()),
            [
                (ItemKind::Idle, 1000, 21_000),
                (ItemKind::Pause(MANUAL), 22_000, 40_000),
                (ItemKind::Idle, 43_000, 50_000),
            ]
        );
        for (second, is_idle) in [(5999, false), (6000, true)] {
            let events = [event(1, 1000), event(2, second)];
            let timeline = Timeline::new(&[], &events, &[]);
            assert_eq!(!stretches(&timeline).is_empty(), is_idle, "{second}");
        }
    }

    #[test]
    fn nothing_is_called_idle_where_something_may_have_been_missed() {
        let missed = Incomplete {
            start_ms: 4000,
            end_ms: 12_000,
            cause: IncompleteCause::ObserverStopped,
        };
        let timeline = Timeline::new(&[], &[event(1, 1000), event(2, 14_000)], &[missed]);
        let kind = ItemKind::Incomplete(IncompleteCause::ObserverStopped);
        assert_eq!(stretches(&timeline), [(kind, 4000, 12_000)]);
    }

    #[test]
    fn an_interrupted_recording_ends_with_the_last_thing_known() {
        let suspended = PauseReason::Suspended(SuspendReason::OutsideScope);
        let lifecycle = changes(&[(0, Change::Started), (3000, Change::Paused(suspended))]);
        let timeline = Timeline::new(&lifecycle, &[event(1, 1000)], &[]);
        assert_eq!(timeline.end_ms(), 3000);
        assert_eq!(
            stretches(&timeline),
            [(ItemKind::Pause(suspended), 3000, 3000)]
        );
        assert_eq!(timeline.end().item, Some(1));
    }

    #[test]
    fn nothing_recorded_can_be_gone_through_too() {
        let empty = Timeline::default();
        assert_eq!(empty.at(5), Position::default());
        assert_eq!(empty.next(Position::default()), Position::default());
        assert_eq!(empty.previous(Position::default()), Position::default());
        assert_eq!(empty.event_at(Position::default()), None);
        assert_eq!(empty.play(Position::default(), 50., true).0.ms, 0);
        assert!(empty.is_over(Position::default()));
    }

    #[test]
    fn a_time_is_about_what_began_last() {
        let timeline = recording();
        let at = |ms| {
            let position = timeline.at(ms);
            let kind = position.item.map(|item| timeline.items()[item].kind);
            (kind, timeline.event_at(position).map(|id| id.0))
        };
        let event = |id| Some(ItemKind::Event(EventId(id)));
        assert_eq!(at(999), (None, None));
        assert_eq!(at(1000), (event(1), Some(1)));
        assert_eq!(at(1001), (Some(ItemKind::Idle), Some(1)));
        assert_eq!(at(21_500), (event(2), Some(2)));
        assert_eq!(at(30_000), (Some(ItemKind::Pause(MANUAL)), Some(2)));
        assert_eq!(at(40_000), (event(2), Some(2)));
        assert_eq!(at(42_000), (event(3), Some(3)));
        assert_eq!(at(99_000), at(50_000));
    }

    #[test]
    fn every_item_can_be_reached_one_by_one() {
        // Saved in another order than they happened, and two at the same time.
        let events = [event(1, 9000), event(2, 2000), event(3, 2000)];
        let timeline = Timeline::new(&changes(&[(0, Change::Started)]), &events, &[]);
        let mut position = Position::default();
        let mut seen = Vec::new();
        for _ in timeline.items() {
            position = timeline.next(position);
            seen.push(timeline.items()[position.item.unwrap()].kind);
        }
        let event = |id| ItemKind::Event(EventId(id));
        assert_eq!(seen, [event(2), event(3), ItemKind::Idle, event(1)]);
        for expected in [2, 1, 0] {
            position = timeline.previous(position);
            assert_eq!(position.item, Some(expected));
        }
        assert_eq!(timeline.previous(position), Position::default());
        // From inside an item, first to its start.
        assert_eq!(timeline.previous(timeline.at(5000)), timeline.start_of(2));
    }

    #[test]
    fn an_event_inside_a_stretch_counts_from_when_it_began() {
        let missed = Incomplete {
            start_ms: 3000,
            end_ms: 9000,
            cause: IncompleteCause::CheckFailed,
        };
        let events = [event(1, 1000), event(2, 5000)];
        let timeline = Timeline::new(&[], &events, &[missed]);
        let within = |ms| Position { ms, item: Some(1) };
        let shown = |ms| timeline.event_at(within(ms)).map(|id| id.0);
        assert_eq!([4999, 5000, 8000].map(shown), [Some(1), Some(2), Some(2)]);
        // Going on from there never goes back, and the other way misses nothing.
        assert_eq!(timeline.next(within(4000)), timeline.start_of(2));
        assert_eq!(timeline.next(within(8000)), timeline.end());
        assert_eq!(timeline.previous(within(8000)), timeline.start_of(2));
        assert_eq!(
            timeline.previous(timeline.start_of(2)),
            timeline.start_of(1)
        );
        assert!(timeline.is_over(within(9000)) && !timeline.is_over(within(8000)));
        assert_eq!(timeline.play(within(8000), 100., false).0.ms, 8100);
    }

    /// The order of events, and the time it takes to play everything.
    fn play(timeline: &Timeline, budget: f64, skips_quiet: bool) -> (Vec<u64>, f64) {
        let (mut position, mut left, mut played) = (Position::default(), 0., 0.);
        let mut seen = Vec::new();
        while !timeline.is_over(position) {
            (position, left) = timeline.play(position, left + budget, skips_quiet);
            played += budget;
            let event = timeline.event_at(position).map(|id| id.0);
            if event != seen.last().copied() {
                seen.extend(event);
            }
        }
        (seen, played - left)
    }

    #[test]
    fn playing_shows_every_event_in_order_and_takes_as_long_as_recording_did() {
        let events = [event(1, 900), event(2, 200), event(3, 200), event(4, 210)];
        let crowded = Timeline::new(&[], &events, &[]);
        // Far more at once than there is between them.
        for budget in [0.5, 25., 200.] {
            assert_eq!(play(&crowded, budget, false).0, [2, 3, 4, 1], "{budget}");
            let (seen, played) = play(&recording(), budget, false);
            assert_eq!(seen, [1, 2, 3]);
            assert!((played - 50_000.).abs() <= 1., "{budget}: {played}");
        }
    }

    #[test]
    fn skipping_leaves_a_second_of_each_quiet_stretch_and_changes_no_time() {
        let timeline = recording();
        let before = timeline.clone();
        let (seen, played) = play(&timeline, 25., true);
        assert_eq!(seen, [1, 2, 3]);
        // 19 of 20 idle seconds, 17 of 18 paused ones and 6 of the last 7 are skipped.
        assert!((played - 8000.).abs() <= 1., "{played}");
        assert_eq!(timeline, before);
    }
}
