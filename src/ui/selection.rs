//! SelectionMode: choosing several songs or albums to act on together.
//! The list or grid keeps its own selection (`GtkMultiSelection`); the
//! window swaps its header for Cancel · "N selected" · Select All and shows
//! an action bar (see `Ui::enter_selection`).

/// A list or grid you can select in.
pub trait Selectable {
    /// Selection mode on or off (off clears the selection).
    fn set_selecting(&self, on: bool);
    fn select_all(&self);
    /// The songs of everything selected, in the order shown.
    fn selected_songs(&self) -> Vec<i64>;
    fn n_selected(&self) -> u32;
    /// Call `f` with the count whenever the selection changes.
    fn on_changed(&self, f: Box<dyn Fn(u32)>);
    /// Test tour: choose these places.
    #[cfg(feature = "devtools")]
    fn choose(&self, positions: &[u32]);
}

/// The header's title while selecting.
pub fn title(n: u32) -> String {
    format!("{n} selected")
}

/// The positions set in a selection.
pub fn positions(sel: &gtk::Bitset) -> Vec<u32> {
    let mut out = Vec::with_capacity(sel.size() as usize);
    if let Some((mut iter, first)) = gtk::BitsetIter::init_first(sel) {
        out.push(first);
        out.extend(&mut iter);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles() {
        assert_eq!(super::title(0), "0 selected");
        assert_eq!(super::title(3), "3 selected");
    }
}
