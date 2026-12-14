use super::*;

impl CompareView {
    pub(super) fn want_opacity(&mut self, texture: &Shared, cx: &mut Context<Self>) {
        let files = [self.earlier_file(texture), texture.later_shown.clone()];
        let known = |file: &String| file.is_empty() || self.opacity.contains_key(file);
        if files.iter().all(known) || self.measured.as_ref() == Some(&files) {
            return;
        }
        let unknown: Vec<String> = files.iter().filter(|f| !known(f)).cloned().collect();
        self.measured = Some(files);
        let app = crate::ui::app(cx);
        self.measuring.run(
            "a texture's opacity",
            cx,
            move |_| {
                unknown
                    .into_iter()
                    .map(|file| (app.opacity_of(&file), file))
                    .collect::<Vec<_>>()
            },
            |view, found, cx| {
                view.measured = None;
                view.opacity
                    .extend(found.into_iter().map(|(opacity, file)| (file, opacity)));
                cx.notify();
            },
        );
    }

    pub(in crate::ui::mods) fn boost(&mut self, cx: &mut Context<Self>) {
        self.raised = !self.raised;
        cx.notify();
    }

    pub(super) fn opacity_of(&self, file: &str) -> Option<&Opacity> {
        self.opacity.get(file)?.as_ref()
    }

    pub(super) fn is_faint(&self, texture: &Shared) -> bool {
        [self.earlier_file(texture), texture.later_shown.clone()]
            .iter()
            .any(|file| self.opacity_of(file).is_some_and(|o| o.raised.is_some()))
    }

    pub(super) fn drawn_from(&self, file: &str) -> String {
        let raised = self.opacity_of(file).filter(|_| self.raised);
        let raised = raised.and_then(|opacity| opacity.raised.clone());
        raised.unwrap_or_else(|| file.to_string())
    }

    #[cfg(test)]
    pub(in crate::ui::mods) fn raised_earlier(&self) -> Option<String> {
        let file = self.earlier_file(&self.texture()?);
        let drawn = self.drawn_from(&file);
        (drawn != file).then_some(drawn)
    }
}
