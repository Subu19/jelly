//! What the island shows at rest: one list of activities, and the rule that
//! picks from it. See docs/island.md.

/// How pressing an activity is, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// The screen is seen by someone.
    Share,
    /// Another computer has the keys.
    Keys,
    /// Time runs out.
    Timer,
    /// Files are copied.
    Work,
    Music,
    /// A critical notice waits.
    Critical,
    /// Things held on the shelf.
    Held,
    Deck,
    Battery,
}

/// Something beside the clock, and how wide it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part<P> {
    pub what: P,
    pub wide: f32,
}

/// Something that goes on, and what it shows on either side of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Activity<P> {
    pub rank: Rank,
    pub lead: Option<Part<P>>,
    pub trail: Option<Part<P>>,
}

/// What the parts are laid out in.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// The most the island may be across.
    pub most: f32,
    /// The clock, and what always sits right after it (the microphone's
    /// dot, with its gap), or 0.
    pub clock: f32,
    pub dot: f32,
    /// Between the clock and what is beside it, and at the island's ends.
    pub gap: f32,
    pub pad: f32,
}

/// What shows, and the room to add on either side of the clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown<P> {
    pub lead: Option<P>,
    pub trail: Option<P>,
    pub before: f32,
    pub after: f32,
}

/// Sides of the clock this near in width are made equal, so that it stays in
/// the middle.
const NEAR: f32 = 12.0;

/// The most pressing activity with something for a side has that side, and
/// nothing shows twice. Where the room is short, the less pressing side
/// leaves first; the clock never does.
pub fn arrange<P: Copy + PartialEq>(mut list: Vec<Activity<P>>, room: Room) -> Shown<P> {
    list.sort_by_key(|activity| activity.rank);
    let mut lead = list.iter().find_map(|a| Some((a.rank, a.lead?)));
    let mut trail = (list.iter())
        .filter_map(|a| Some((a.rank, a.trail?)))
        .find(|(_, part)| lead.is_none_or(|(_, lead)| lead.what != part.what));
    let side = |part: Option<(Rank, Part<P>)>| part.map_or(0.0, |(_, part)| part.wide + room.gap);
    let wide = |lead, trail| side(lead) + room.clock + room.dot + side(trail) + 2.0 * room.pad;
    while wide(lead, trail) > room.most && (lead.is_some() || trail.is_some()) {
        // Of one activity, what it is stays longer than what it says.
        match (lead, trail) {
            (Some((l, _)), Some((t, _))) if l > t => lead = None,
            (_, Some(_)) => trail = None,
            _ => lead = None,
        }
    }
    let (before, after) = evened(side(lead), room.dot + side(trail));
    // Evening them out is a nicety: not where there is no room for it.
    let fits = wide(lead, trail) + before + after <= room.most;
    let (before, after) = if fits { (before, after) } else { (0.0, 0.0) };
    let what = |part: Option<(Rank, Part<P>)>| part.map(|(_, part)| part.what);
    Shown { lead: what(lead), trail: what(trail), before, after }
}

/// The room to add before and after the clock, for sides so wide: about as
/// wide as each other, they are made equal; otherwise none, and the clock
/// slides a little.
fn evened(before: f32, after: f32) -> (f32, f32) {
    if (before - after).abs() > NEAR {
        return (0.0, 0.0);
    }
    let most = before.max(after);
    (most - before, most - after)
}

#[cfg(test)]
mod tests {
    use super::{Rank::*, *};

    const ROOM: Room = Room { most: 1000.0, clock: 36.0, dot: 0.0, gap: 8.0, pad: 12.0 };

    fn part(what: &str, wide: f32) -> Option<Part<&str>> {
        Some(Part { what, wide })
    }
    fn share() -> Activity<&'static str> {
        Activity { rank: Share, lead: part("red", 8.0), trail: part("time", 30.0) }
    }
    fn keys() -> Activity<&'static str> {
        Activity { rank: Keys, lead: part("keys", 16.0), trail: None }
    }
    fn music() -> Activity<&'static str> {
        Activity { rank: Music, lead: part("art", 20.0), trail: part("meter", 34.0) }
    }
    /// Without a cover, the meter stands for it.
    fn bare() -> Activity<&'static str> {
        Activity { lead: part("meter", 34.0), ..music() }
    }
    fn trails(rank: Rank, what: &'static str) -> Activity<&'static str> {
        Activity { rank, lead: None, trail: part(what, 24.0) }
    }
    fn sides(list: Vec<Activity<&'static str>>, room: Room) -> [Option<&'static str>; 2] {
        let shown = arrange(list, room);
        [shown.lead, shown.trail]
    }

    #[test]
    fn each_side_holds_the_most_pressing_thing() {
        let shows = |list| sides(list, ROOM);
        assert_eq!(shows(vec![]), [None, None], "at rest: only the clock");
        assert_eq!(shows(vec![bare()]), [Some("meter"), None], "nothing twice");
        assert_eq!(shows(vec![music()]), [Some("art"), Some("meter")]);
        assert_eq!(shows(vec![music(), keys(), share()]), [Some("red"), Some("time")]);
        assert_eq!(shows(vec![keys(), bare()]), [Some("keys"), Some("meter")]);
        let (dot, deck, low) =
            (trails(Critical, "dot"), trails(Deck, "deck"), trails(Battery, "low"));
        assert_eq!(shows(vec![low, deck, dot]), [None, Some("dot")]);
        assert_eq!(shows(vec![low, deck]), [None, Some("deck")]);
        assert_eq!(shows(vec![low]), [None, Some("low")]);
        assert_eq!(shows(vec![deck, bare()]), [Some("meter"), Some("deck")]);
    }

    #[test]
    fn with_too_little_room_the_least_pressing_leaves_first() {
        let within = |most| Room { most, ..ROOM };
        // Clock and padding 60, art 28, meter 42.
        assert_eq!(sides(vec![music()], within(130.0)), [Some("art"), Some("meter")]);
        assert_eq!(sides(vec![music()], within(129.0)), [Some("art"), None]);
        assert_eq!(sides(vec![music()], within(87.0)), [None, None], "the clock stays");
        assert_eq!(sides(vec![music()], within(0.0)), [None, None]);
        let late = Activity { rank: Battery, lead: part("late", 20.0), trail: None };
        let deck = trails(Deck, "deck");
        assert_eq!(sides(vec![late, deck], within(100.0)), [None, Some("deck")]);
    }

    #[test]
    fn it_never_grows_past_its_room() {
        let lists = [vec![], vec![music()], vec![share(), keys()], vec![bare(), keys()]];
        for list in lists {
            for most in (60..200).map(|most| most as f32) {
                for dot in [0.0, 10.0] {
                    let shown = arrange(list.clone(), Room { most, dot, ..ROOM });
                    let of = |what: Option<&str>| {
                        let parts = list.iter().flat_map(|a| [a.lead, a.trail]).flatten();
                        let mut wide = parts.filter(|p| Some(p.what) == what).map(|p| p.wide);
                        wide.next().map_or(0.0, |wide| wide + ROOM.gap)
                    };
                    let wide = of(shown.lead) + of(shown.trail) + shown.before + shown.after;
                    let least = ROOM.clock + dot + 2.0 * ROOM.pad;
                    assert!(wide + least <= most.max(least), "{shown:?} in {most}");
                }
            }
        }
    }

    #[test]
    fn the_clock_stays_in_the_middle_between_sides_about_as_wide() {
        assert_eq!(evened(0.0, 0.0), (0.0, 0.0), "alone");
        assert_eq!(evened(0.0, 10.0), (10.0, 0.0), "the microphone does not move it");
        assert_eq!(evened(30.0, 24.0), (0.0, 6.0));
        assert_eq!(evened(28.0, 40.0), (12.0, 0.0), "just near enough");
        assert_eq!(evened(28.0, 0.0), (0.0, 0.0), "one side only: nothing is reserved");
        assert_eq!(evened(16.0, 40.0), (0.0, 0.0));
    }
}
