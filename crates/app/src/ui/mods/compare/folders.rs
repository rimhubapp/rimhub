use super::*;
use crate::workspace::textures::{every_folder, is_in, rows};

impl CompareView {
    /// The folders closed, kept apart while a filter is on: what it finds is shown at first.
    fn closed(&mut self, cx: &gpui::App) -> &mut BTreeSet<String> {
        match self.filter.read(cx).text().trim().is_empty() {
            true => &mut self.closed,
            false => &mut self.closed_found,
        }
    }

    pub(super) fn follow_filter(&mut self, cx: &mut Context<Self>) {
        self.closed_found.clear();
        self.difference = None;
        self.refilter(cx);
        self.chosen = self.next_texture(0, 1).unwrap_or(0);
        self.scroll.borrow_mut().contain(px(0.), px(0.));
        cx.notify();
    }

    pub(super) fn refilter(&mut self, cx: &gpui::App) {
        let filter = self.filter.read(cx).text().to_string();
        let found = self.comparison.as_ref().map(|c| c.filtered(&filter));
        self.listed = Rc::new(found.into_iter().flatten().cloned().collect());
        self.lay_out(cx);
    }

    fn lay_out(&mut self, cx: &gpui::App) {
        let listed = self.listed.clone();
        self.rows = Rc::new(rows(&listed, self.closed(cx)));
    }

    fn next_texture(&self, from: usize, by: isize) -> Option<usize> {
        let mut at = from;
        loop {
            if let Row::Texture { at, .. } = self.rows.get(at)? {
                return Some(*at);
            }
            at = at.checked_add_signed(by)?;
        }
    }

    /// The row of the texture chosen, or of the closed folder it is in.
    pub(super) fn chosen_row(&self) -> Option<usize> {
        let name = &self.listed.get(self.chosen)?.name;
        self.rows.iter().position(|row| match row {
            Row::Texture { at, .. } => *at == self.chosen,
            Row::Folder { path, open, .. } => !open && is_in(name, path),
        })
    }

    pub(in crate::ui::mods) fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = self.chosen_row().and_then(|row| row.checked_add_signed(by));
        if let Some(next) = next.and_then(|row| self.next_texture(row, by)) {
            self.chosen = next;
            self.difference = None;
        }
        self.show_chosen(cx);
        cx.notify();
    }

    fn show_chosen(&self, cx: &gpui::App) {
        let tops = self.tops(cx.global::<Theme>());
        if let Some(row) = self.chosen_row() {
            self.scroll.borrow_mut().contain(tops[row], tops[row + 1]);
        }
    }

    pub(in crate::ui::mods) fn fold(&mut self, folder: &str, cx: &mut Context<Self>) {
        let closed = self.closed(cx);
        if !closed.remove(folder) {
            closed.insert(folder.to_string());
        }
        self.lay_out(cx);
        cx.notify();
    }

    pub(super) fn all_open(&self) -> Option<bool> {
        let mut folders = self.rows.iter().filter_map(|row| match row {
            Row::Folder { open, .. } => Some(*open),
            Row::Texture { .. } => None,
        });
        let first = folders.next()?;
        Some(first && folders.all(|open| open))
    }

    pub(in crate::ui::mods) fn fold_all(&mut self, cx: &mut Context<Self>) {
        *self.closed(cx) = match self.all_open() {
            Some(true) => every_folder(&self.listed),
            _ => BTreeSet::new(),
        };
        self.lay_out(cx);
        self.show_chosen(cx);
        cx.notify();
    }

    pub(super) fn tops(&self, theme: &Theme) -> Rc<[Pixels]> {
        let (texture, folder) = (Self::row_height(theme), theme.row());
        let heights = self.rows.iter().map(|row| match row {
            Row::Texture { .. } => texture,
            Row::Folder { .. } => folder,
        });
        let mut top = px(0.);
        std::iter::once(top)
            .chain(heights.map(|height| {
                top += height;
                top
            }))
            .collect()
    }

    #[cfg(test)]
    pub(in crate::ui::mods) fn names(&self) -> Vec<String> {
        let shown = self.rows.iter().map(|row| match row {
            Row::Texture { at, .. } => self.listed[*at].name.clone(),
            Row::Folder { path, .. } => format!("{path}/"),
        });
        shown.collect()
    }

    #[cfg(test)]
    pub(in crate::ui::mods) fn chosen_name(&self) -> String {
        self.texture().map(|t| t.name).unwrap_or_default()
    }
}
