use super::{notices, prompt};
use crate::words::put;
use gpui::{AnyWindowHandle, App, Context, Window};
use rimstack_core::{say, sources::release::Release};

const PENDING: &str = "pendingRelease";
const SEEN: &str = "seenReleaseBuild";

fn lines(notes: &str) -> Vec<prompt::Line> {
    if notes.trim().is_empty() {
        return vec![prompt::Line::Text(put(&say!(
            "The release page has the latest details."
        )))];
    }
    notes
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| prompt::Line::Text(line.trim().to_owned()))
        .collect()
}

pub(super) fn offer(release: Release, window: &mut Window, cx: &mut App) {
    prompt::ask(
        prompt::Question {
            title: put(&say!("RimStack {} is available", release.version)),
            lines: lines(&release.notes),
            label: put(&say!("Open downloads")),
            danger: false,
            run: Box::new(move |_, cx| {
                let app = super::app(cx);
                let saved = serde_json::to_string(&release).expect("release fields serialize");
                if let Err(error) = app.set_setting(PENDING, &saved) {
                    notices::say(put(error.sentence()), notices::Tone::Err, cx);
                }
                cx.open_url(&release.page);
            }),
        },
        window,
        cx,
    );
}

pub(super) fn whats_new<T: 'static>(
    window: AnyWindowHandle,
    existing_install: bool,
    cx: &mut Context<T>,
) {
    let app = super::app(cx);
    let build = crate::workspace::release_build_id();
    let (seen, pending) = {
        let settings = app.settings();
        let seen = settings.get(SEEN).map(str::to_owned);
        let pending = settings
            .get(PENDING)
            .and_then(|saved| serde_json::from_str::<Release>(saved).ok())
            .filter(|release| release.version == build);
        (seen, pending)
    };
    if seen.as_deref() == Some(build.as_str()) {
        return;
    }
    if seen.is_none() && pending.is_none() && !existing_install {
        let _ = app.set_setting(SEEN, &build);
        return;
    }
    crate::jobs::run(
        "installed release notes",
        cx,
        move || match pending {
            Some(release) => Ok(Some(release)),
            None => crate::workspace::installed_release(),
        },
        move |_, found, cx| {
            let Ok(found) = found else { return };
            let Some(release) = found else {
                let _ = app.set_setting(SEEN, &build);
                return;
            };
            cx.spawn(async move |_, cx| {
                loop {
                    match window.update(cx, |_, window, cx| {
                        if prompt::occupied(cx) {
                            return false;
                        }
                        prompt::ask(
                            prompt::Question {
                                title: put(&say!("What's new in RimStack {}", release.version)),
                                lines: lines(&release.notes),
                                label: put(&say!("Done")),
                                danger: false,
                                run: Box::new(|_, _| {}),
                            },
                            window,
                            cx,
                        );
                        true
                    }) {
                        Ok(true) => {
                            let _ = app.set_setting(PENDING, "");
                            let _ = app.set_setting(SEEN, &build);
                            break;
                        }
                        Ok(false) => {
                            cx.background_executor()
                                .timer(std::time::Duration::from_secs(1))
                                .await
                        }
                        Err(_) => break,
                    }
                }
            })
            .detach();
        },
    );
}
