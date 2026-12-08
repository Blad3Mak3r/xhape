//! The keys of the menus of the kit. `.slint` has no loops, and which row a key moves to is not the
//! view's business, so `MenuNav` asks here.

use crate::{MenuEntry, MenuKind, MenuLeaf};

/// The row `direction` (1 or -1) steps to from `from`, wrapping, over the rows of which `choosable` says
/// yes; -1 when there is none. From -1 forwards it is the first one, from the length backwards the last.
pub fn next_row(len: usize, choosable: impl Fn(usize) -> bool, from: i32, direction: i32) -> i32 {
    let n = len as i32;
    (1..=n)
        .map(|k| (from + direction * k).rem_euclid(n.max(1)))
        .find(|&at| choosable(at as usize))
        .unwrap_or(-1)
}

fn leaf_choosable(leaf: &MenuLeaf) -> bool {
    leaf.kind == MenuKind::Item && !leaf.disabled
}

fn entry_choosable(entry: &MenuEntry) -> bool {
    matches!(entry.kind, MenuKind::Item | MenuKind::Submenu) && !entry.disabled
}

/// Installs the handlers of the `MenuNav` global of a window; a window that draws a menu needs it.
#[macro_export]
macro_rules! apply_menu_nav {
    ($window:expr) => {{
        use slint::Model as _;
        let nav = $window.global::<$crate::MenuNav>();
        nav.on_next(|entries, from, direction| {
            let rows: Vec<_> = entries.iter().collect();
            $crate::menu::next_row(
                rows.len(),
                |at| $crate::menu::entry_ok(&rows[at]),
                from,
                direction,
            )
        });
        nav.on_next_leaf(|leaves, from, direction| {
            let rows: Vec<_> = leaves.iter().collect();
            $crate::menu::next_row(
                rows.len(),
                |at| $crate::menu::leaf_ok(&rows[at]),
                from,
                direction,
            )
        });
    }};
}

#[doc(hidden)]
pub fn entry_ok(entry: &MenuEntry) -> bool {
    entry_choosable(entry)
}

#[doc(hidden)]
pub fn leaf_ok(leaf: &MenuLeaf) -> bool {
    leaf_choosable(leaf)
}

/// What a window of the app needs of the kit: the fonts of the machine and the keys of the menus.
#[macro_export]
macro_rules! apply_widgets {
    ($window:expr) => {{
        $crate::apply_theme!($window);
        $crate::apply_menu_nav!($window);
    }};
}

#[cfg(test)]
mod tests {
    use super::next_row;

    // Rows: 0 item, 1 rule, 2 item, 3 disabled, 4 item.
    const CHOOSABLE: [bool; 5] = [true, false, true, false, true];
    fn at(from: i32, direction: i32) -> i32 {
        next_row(CHOOSABLE.len(), |i| CHOOSABLE[i], from, direction)
    }

    #[test]
    fn next_row_should_skip_rules_and_disabled_rows() {
        assert_eq!(at(0, 1), 2);
        assert_eq!(at(2, 1), 4);
        assert_eq!(at(4, -1), 2);
    }

    #[test]
    fn next_row_should_wrap_and_find_the_ends() {
        assert_eq!(at(4, 1), 0);
        assert_eq!(at(0, -1), 4);
        assert_eq!(at(-1, 1), 0);
        assert_eq!(at(5, -1), 4);
    }

    #[test]
    fn next_row_should_answer_minus_one_without_a_choosable_row() {
        assert_eq!(next_row(3, |_| false, -1, 1), -1);
        assert_eq!(next_row(0, |_| true, -1, 1), -1);
    }
}
