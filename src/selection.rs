//! Multiple selection in the track table (pure logic, tested): click,
//! Shift-click (range from the anchor), Ctrl/Cmd-click (toggle one),
//! Ctrl/Cmd+Shift-click (add a range), Ctrl/Cmd+A.

use std::collections::HashSet;

use library::TrackId;

/// Selected tracks of the browser.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    ids: HashSet<TrackId>,
    /// Start of Shift ranges (the last plain or Ctrl click).
    pub anchor: Option<TrackId>,
    /// Last clicked track (the one actions on "the" track use).
    pub focus: Option<TrackId>,
}

impl Selection {
    /// A click on `id` in `view` with the modifiers held.
    pub fn click(&mut self, view: &[TrackId], id: TrackId, shift: bool, ctrl: bool) {
        let anchor_pos = self.anchor.and_then(|a| view.iter().position(|x| *x == a));
        match (shift, anchor_pos, view.iter().position(|x| *x == id)) {
            (true, Some(a), Some(b)) => {
                let (lo, hi) = (a.min(b), a.max(b));
                if !ctrl {
                    self.ids.clear();
                }
                self.ids.extend(view[lo..=hi].iter().copied());
            }
            _ if ctrl => {
                if !self.ids.remove(&id) {
                    self.ids.insert(id);
                }
                self.anchor = Some(id);
            }
            _ => {
                self.ids.clear();
                self.ids.insert(id);
                self.anchor = Some(id);
            }
        }
        self.focus = Some(id);
    }

    /// Only this track.
    pub fn set_single(&mut self, id: TrackId) {
        self.ids.clear();
        self.ids.insert(id);
        self.anchor = Some(id);
        self.focus = Some(id);
    }

    /// Everything in the view.
    pub fn select_all(&mut self, view: &[TrackId]) {
        self.ids = view.iter().copied().collect();
        if self.anchor.is_none() {
            self.anchor = view.first().copied();
        }
    }

    /// Is a track selected?
    pub fn contains(&self, id: TrackId) -> bool {
        self.ids.contains(&id)
    }

    /// Number of selected tracks.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Nothing selected?
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The selected tracks in view order. Only tracks in the view count: a
    /// track hidden by the search or a filter is never acted on.
    pub fn ordered(&self, view: &[TrackId]) -> Vec<TrackId> {
        if self.ids.is_empty() {
            return Vec::new();
        }
        view.iter().copied().filter(|i| self.contains(*i)).collect()
    }

    /// The view changed (search, filter, other list): hidden tracks leave
    /// the selection; anchor and focus move to a visible selected track.
    pub fn restrict_to(&mut self, view: &[TrackId]) {
        if self.ids.is_empty() && self.anchor.is_none() && self.focus.is_none() {
            return;
        }
        let visible: HashSet<TrackId> = view.iter().copied().collect();
        self.ids.retain(|i| visible.contains(i));
        let first = view.iter().copied().find(|i| self.ids.contains(i));
        if self.focus.is_some_and(|f| !self.ids.contains(&f)) {
            self.focus = first;
        }
        if self.anchor.is_some_and(|a| !visible.contains(&a)) {
            self.anchor = self.focus.or(first);
        }
    }

    /// What an action on the row `id` acts on: the whole selection if the
    /// row is part of it, else only that row.
    pub fn targets(&self, view: &[TrackId], id: TrackId) -> Vec<TrackId> {
        if self.contains(id) {
            self.ordered(view)
        } else {
            vec![id]
        }
    }

    /// Drop tracks that no longer exist.
    pub fn retain(&mut self, exists: impl Fn(TrackId) -> bool) {
        self.ids.retain(|i| exists(*i));
        if self.focus.is_some_and(|f| !exists(f)) {
            self.focus = None;
        }
        if self.anchor.is_some_and(|f| !exists(f)) {
            self.anchor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: [TrackId; 6] = [10, 11, 12, 13, 14, 15];

    #[test]
    fn plain_ctrl_and_shift_clicks() {
        let mut s = Selection::default();
        s.click(&V, 11, false, false);
        assert_eq!(s.ordered(&V), vec![11]);
        // Shift: range from the anchor, both directions.
        s.click(&V, 14, true, false);
        assert_eq!(s.ordered(&V), vec![11, 12, 13, 14]);
        s.click(&V, 10, true, false);
        assert_eq!(s.ordered(&V), vec![10, 11], "range replaced, anchor kept");
        // Ctrl toggles single rows and moves the anchor.
        s.click(&V, 13, false, true);
        assert_eq!(s.ordered(&V), vec![10, 11, 13]);
        s.click(&V, 10, false, true);
        assert_eq!(s.ordered(&V), vec![11, 13]);
        // Ctrl+Shift adds a range from the new anchor (12).
        s.click(&V, 12, false, true);
        s.click(&V, 15, true, true);
        assert_eq!(s.ordered(&V), vec![11, 12, 13, 14, 15]);
        assert_eq!(s.focus, Some(15));
        // A plain click starts over.
        s.click(&V, 12, false, false);
        assert_eq!(s.ordered(&V), vec![12]);
    }

    #[test]
    fn select_all_targets_and_retain() {
        let mut s = Selection::default();
        s.select_all(&V);
        assert_eq!(s.len(), 6);
        assert_eq!(s.targets(&V, 12), V.to_vec(), "action on the selection");
        s.click(&V, 12, false, false);
        assert_eq!(s.targets(&V, 14), vec![14], "row outside the selection");
        // Shift without an anchor in the view selects just the row.
        let mut t = Selection::default();
        t.click(&V, 13, true, false);
        assert_eq!(t.ordered(&V), vec![13]);
        // Removed tracks leave the selection.
        s.select_all(&V);
        s.retain(|i| i % 2 == 0);
        assert_eq!(s.ordered(&V), vec![10, 12, 14]);
        // Selected tracks filtered out of the view are not acted on.
        assert_eq!(s.ordered(&[14]), vec![14]);
    }

    #[test]
    fn hidden_tracks_leave_the_selection_and_are_never_removed() {
        let mut lib = library::Library::in_memory();
        let ids = lib
            .add_scanned(
                ["a", "b", "c", "d", "e"]
                    .iter()
                    .map(|n| library::Track {
                        path: format!("/m/{n}.mp3").into(),
                        title: n.to_string(),
                        ..Default::default()
                    })
                    .collect(),
            )
            .unwrap();
        let mut s = Selection::default();
        s.click(&ids, ids[0], false, false);
        s.click(&ids, ids[3], true, false);
        assert_eq!(s.len(), 4);
        // The search hides track 1.
        let view: Vec<TrackId> = ids.iter().copied().filter(|i| *i != ids[1]).collect();
        s.restrict_to(&view);
        assert_eq!(s.len(), 3, "shown count = visible selection");
        let targets = s.targets(&view, ids[2]);
        assert_eq!(targets, vec![ids[0], ids[2], ids[3]]);
        lib.remove(&targets).unwrap();
        assert_eq!(lib.len(), 2);
        assert!(lib.get(ids[1]).is_some(), "the hidden track stays");
        // Anchor and focus hidden: they move to a visible selected track.
        s.click(&view, ids[0], false, false);
        s.click(&view, ids[4], false, true);
        s.restrict_to(&[ids[0]]);
        assert_eq!(s.focus, Some(ids[0]));
        assert_eq!(s.anchor, Some(ids[0]));
        s.restrict_to(&[]);
        assert!(s.is_empty() && s.focus.is_none() && s.anchor.is_none());
    }
}
