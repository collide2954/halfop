//! The messages that the user selected as a whole.

use halfop_link::Position;

/// All messages from one place to another, in the order of the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Where the user started.
    start: Position,
    /// Where the user is now, which can be above the start.
    pub end: Position,
}

impl Selection {
    pub const fn one(place: Position) -> Self {
        Self { start: place, end: place }
    }

    /// Goes from the same start to another end.
    #[must_use]
    pub const fn to(self, end: Position) -> Self {
        Self { end, ..self }
    }

    pub fn has(self, place: Position) -> bool {
        (self.start.min(self.end)..=self.start.max(self.end)).contains(&place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_goes_in_both_directions() {
        let place = |time| Position { time, id: 100 - time };
        let selection = Selection::one(place(5));
        let has = |selection: Selection| (0..10).filter(move |time| selection.has(place(*time)));
        assert_eq!(has(selection).collect::<Vec<_>>(), [5]);
        assert_eq!(has(selection.to(place(7))).collect::<Vec<_>>(), [5, 6, 7]);
        assert_eq!(has(selection.to(place(7)).to(place(3))).collect::<Vec<_>>(), [3, 4, 5]);
    }
}
