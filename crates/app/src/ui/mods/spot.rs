use super::Mods;
use super::list::ModList;
use crate::workspace::load_order::Side;
use gpui::{Context, Pixels, px};
use rimstack_core::mods::library::ModId;
use std::collections::HashMap;

/// Where a list was scrolled to, held by its mods: rows come and go around them.
pub struct Spot {
    /// The first mod shown, then those to fall back on, the nearest below it first.
    nearest: Vec<ModId>,
    /// How far below that mod's top the list's own was; less than 0 under a heading.
    within: Pixels,
    top: Pixels,
}

impl Spot {
    fn carried(&mut self, same: &HashMap<ModId, ModId>) {
        let kept = self.nearest.iter().filter_map(|id| same.get(id).copied());
        self.nearest = kept.collect();
    }
}

impl ModList {
    fn spot(&self) -> Spot {
        let top = self.scroll().borrow().top();
        let rows = &self.shown().rows;
        let is_mod = |at: &usize| rows[*at].mod_id.is_some();
        let first = (self.top_row()..rows.len()).find(is_mod);
        let at = first.unwrap_or(rows.len());
        let (above, below) = rows.split_at(at);
        Spot {
            nearest: below
                .iter()
                .chain(above.iter().rev())
                .filter_map(|row| row.mod_id)
                .collect(),
            within: first.map_or(px(0.), |at| top - self.row_top(at)),
            top,
        }
    }

    fn return_to(&mut self, spot: &Spot, cx: &mut Context<Self>) {
        let rows: HashMap<ModId, usize> = (self.shown().rows.iter().enumerate())
            .filter_map(|(at, row)| Some((row.mod_id?, at)))
            .collect();
        let at = spot.nearest.iter().find_map(|id| rows.get(id));
        let top = at.map_or(spot.top, |at| self.row_top(*at) + spot.within);
        self.scroll().borrow_mut().rest_at(top);
        cx.notify();
    }
}

impl Mods {
    /// Called with the rows of before the filter still shown.
    pub(super) fn keep_spots(&mut self, cx: &gpui::App) {
        if self.before_filter.is_none() {
            let spot = |side| self.list(side).read(cx).spot();
            self.before_filter = Some([spot(Side::Active), spot(Side::Inactive)]);
        }
    }

    pub(super) fn return_to_spots(&mut self, cx: &mut Context<Self>) {
        let Some(spots) = self.before_filter.take() else {
            return;
        };
        for (side, spot) in [Side::Active, Side::Inactive].into_iter().zip(&spots) {
            let list = self.list(side).clone();
            list.update(cx, |list, cx| list.return_to(spot, cx));
        }
    }

    pub(super) fn carry_spots(&mut self, same: &HashMap<ModId, ModId>) {
        for spot in self.before_filter.iter_mut().flatten() {
            spot.carried(same);
        }
    }
}
