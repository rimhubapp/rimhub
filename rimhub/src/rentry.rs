//! Lists to and from Rentry.co, through core's client. A page is public, so one is only ever made
//! by pressing Publish after being told so; reading one happens when its link is imported. The
//! network is asked on a thread, and not at all for made-up mods or headless runs.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use rimstack_core::sources::rentry::{self, Published};

use crate::app::{Action, App};
use crate::language::tr;
use crate::tr;

pub trait Web: Send + Sync {
    fn publish(&self, listing: &str) -> Result<Published, String>;
    fn fetch(&self, page: &str) -> Result<String, String>;
}

struct Site;

impl Web for Site {
    fn publish(&self, listing: &str) -> Result<Published, String> {
        rentry::publish(listing).map_err(|e| e.to_string())
    }

    fn fetch(&self, page: &str) -> Result<String, String> {
        rentry::fetch(page).map_err(|e| e.to_string())
    }
}

enum Done {
    Published(Result<Published, String>),
    Fetched {
        name: String,
        text: Result<String, String>,
    },
}

#[derive(Default)]
pub struct State {
    /// `None` where nothing may be sent or fetched.
    pub web: Option<Arc<dyn Web>>,
    /// The player is being told the page will be public.
    pub asking: bool,
    /// The page last published, with the code that edits it. Kept in memory only.
    pub published: Option<Published>,
    busy: Option<Receiver<Done>>,
}

impl State {
    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }
}

pub fn attach(app: &mut App, headless: bool) {
    let web: Option<Arc<dyn Web>> =
        (app.game.is_some() && !headless).then(|| Arc::new(Site) as Arc<dyn Web>);
    app.rentry = State {
        web,
        ..State::default()
    };
}

fn web(app: &App) -> Result<Arc<dyn Web>, String> {
    if app.rentry.busy() {
        return Err(tr("Still waiting for Rentry.co").into());
    }
    app.rentry
        .web
        .clone()
        .ok_or_else(|| tr("Rentry.co is only reached for your installed mods").into())
}

fn start(app: &mut App, job: impl FnOnce() -> Done + Send + 'static) {
    let waker = app.waker.clone();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(job());
        if let Some(wake) = waker {
            wake();
        }
    });
    app.rentry.busy = Some(receive);
}

/// Reads the page `page` and keeps what it lists under `name`, once it answers.
pub fn import(app: &mut App, name: &str, page: String) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err(tr("Give the list a name").into());
    }
    let web = web(app)?;
    let name = name.to_owned();
    start(app, move || Done::Fetched {
        text: web.fetch(&page),
        name,
    });
    Ok(tr("Reading the Rentry.co page…").into())
}

pub fn poll(app: &mut App) -> bool {
    let Some(done) = app.rentry.busy.as_ref().and_then(|rx| rx.try_recv().ok()) else {
        return false;
    };
    app.rentry.busy = None;
    match done {
        Done::Published(Ok(page)) => {
            app.notice = tr!("Published at {}", page.url);
            app.rentry.published = Some(page);
        }
        Done::Published(Err(why)) => app.notice = tr!("Not published. {}", why),
        // A page's text that is itself a link would be fetched for ever.
        Done::Fetched {
            name,
            text: Ok(text),
        } if rentry::link_id(&text).is_none() => {
            let import = Action::ListImport { name, text };
            if let Err(why) = app.apply(&import) {
                app.notice = why;
            }
        }
        Done::Fetched { text: Ok(_), .. } => {
            app.notice = tr("That Rentry.co page holds no list").into();
        }
        Done::Fetched { text: Err(why), .. } => app.notice = why,
    }
    true
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    match action {
        Action::RentryAsk => {
            web(app)?;
            app.rentry.asking = true;
            Ok(tr("The page will be public: press Publish to make it").into())
        }
        Action::RentryCancel => {
            app.rentry.asking = false;
            Ok(tr("Nothing was published").into())
        }
        Action::RentryPublish => {
            if !app.rentry.asking {
                return Err(tr("Choose Share on Rentry.co first").into());
            }
            let web = web(app)?;
            let listing = crate::lists::order_listing(app);
            app.rentry.asking = false;
            app.rentry.published = None;
            start(app, move || Done::Published(web.publish(&listing)));
            Ok(tr("Publishing on Rentry.co…").into())
        }
        Action::RentryCopy { code } => {
            let page = app
                .rentry
                .published
                .as_ref()
                .ok_or_else(|| tr("No page has been published").to_owned())?;
            let (text, said) = if *code {
                (page.edit_code.clone(), tr("Copied the edit code"))
            } else {
                (page.url.clone(), tr("Copied the link"))
            };
            app.clipboard = Some(text);
            Ok(said.into())
        }
        Action::RentryDismiss => {
            app.rentry.published = None;
            Ok(String::new())
        }
        _ => Err(tr("Not a window action").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<String>>,
    }

    impl Web for Fake {
        fn publish(&self, listing: &str) -> Result<Published, String> {
            self.sent.lock().unwrap().push(listing.to_owned());
            Ok(Published {
                url: "https://rentry.co/made-up".into(),
                edit_code: "code".into(),
            })
        }

        fn fetch(&self, page: &str) -> Result<String, String> {
            assert_eq!(page, "made-up");
            Ok("Roads [ann.roads]".into())
        }
    }

    fn settle(app: &mut App) {
        let until = Instant::now() + Duration::from_secs(10);
        while app.rentry.busy() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
            app.poll();
        }
    }

    #[test]
    fn nothing_is_published_without_asking_first_and_pressing_publish() {
        let mut a = App::demo();
        assert!(a.apply(&Action::RentryAsk).is_err(), "made-up mods");
        let fake = Arc::new(Fake::default());
        a.rentry.web = Some(fake.clone());
        assert!(a.apply(&Action::RentryPublish).is_err());
        a.apply(&Action::RentryAsk).unwrap();
        a.apply(&Action::RentryCancel).unwrap();
        assert!(a.apply(&Action::RentryPublish).is_err());
        assert!(fake.sent.lock().unwrap().is_empty());

        a.apply(&Action::RentryAsk).unwrap();
        a.apply(&Action::RentryPublish).unwrap();
        settle(&mut a);
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
        a.apply(&Action::RentryCopy { code: false }).unwrap();
        assert_eq!(a.clipboard.as_deref(), Some("https://rentry.co/made-up"));
        a.apply(&Action::RentryDismiss).unwrap();
        assert!(a.apply(&Action::RentryCopy { code: true }).is_err());
    }

    #[test]
    fn importing_a_pages_link_keeps_the_list_it_holds() {
        let mut a = App::demo();
        a.rentry.web = Some(Arc::new(Fake::default()));
        a.apply(&Action::ListImport {
            name: "Shared".into(),
            text: " https://rentry.co/made-up ".into(),
        })
        .unwrap();
        settle(&mut a);
        assert_eq!(a.lists.find("Shared").unwrap().ids, ["ann.roads"]);
    }
}
