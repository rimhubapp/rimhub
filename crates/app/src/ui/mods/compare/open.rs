use super::*;
use crate::ui::menu::{self, Entry};

impl CompareView {
    /// `one` is the side clicked; a row of the list is of both.
    pub(in crate::ui::mods) fn open_menu(
        &self,
        texture: &Shared,
        one: Option<bool>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entries = Vec::new();
        for earlier in [true, false] {
            if one.is_some_and(|one| one != earlier) {
                continue;
            }
            if !entries.is_empty() {
                entries.push(Entry::Line);
            }
            if one.is_none() {
                entries.push(Entry::Title(self.side_name(texture, earlier).into()));
            }
            let (shown, me) = (texture.clone(), cx.entity().downgrade());
            let image = Entry::item(put(&say!("Open image")), move |_, cx| {
                let _ = me.update(cx, |view, cx| view.open_image(&shown, earlier, cx));
            });
            entries.push(image.icon("image").into());
            if let Some(file) = texture.on_disk(earlier).map(String::from) {
                let folder = Entry::item(put(&say!("Open folder")), move |_, cx| {
                    cx.reveal_path(std::path::Path::new(&file))
                });
                entries.push(folder.icon("folder-open").into());
            }
        }
        menu::open_at(at, entries, window, cx);
    }

    fn open_image(&mut self, texture: &Shared, earlier: bool, cx: &mut Context<Self>) {
        let (app, texture) = (crate::ui::app(cx), texture.clone());
        crate::jobs::run(
            "a texture to open",
            cx,
            move || app.picture_to_open(&texture, earlier),
            |view, unpacked, cx| match unpacked {
                Ok(file) => cx.open_with_system(&file),
                Err(problem) => {
                    view.problem = crate::words::said_of(&problem);
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn side_name(&self, texture: &Shared, earlier: bool) -> String {
        match (earlier, &self.comparison) {
            (true, Some(comparison)) => comparison.earlier.name.clone(),
            _ => texture.later_name.clone(),
        }
    }
}
