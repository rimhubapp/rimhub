use super::*;
use rune::TextEdit;
use serde::{Deserialize, Serialize};

const BYTES: usize = 8 * 1024 * 1024;
#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    description: String,
    tags: String,
    images: Vec<String>,
    ids: Vec<String>,
    files: Vec<(String, String)>,
}

impl Saved {
    /// What the library says about a draft: how many mods and settings files it names.
    pub fn summary(&self) -> String {
        format!(
            "{} · {}",
            tr_n!(self.ids.len(), "{} mod", "{} mods"),
            tr_n!(self.files.len(), "{} settings file", "{} settings files")
        )
    }
}

#[derive(Default)]
pub struct Editor {
    pub name: TextEdit,
    pub description: TextEdit,
    pub tags: TextEdit,
    pub search: TextEdit,
    pub images: Vec<String>,
    pub saved: Vec<Saved>,
    pub status: String,
    opened: Option<String>,
    original: Option<Vec<u8>>,
    loaded: bool,
    job: Option<Receiver<Result<Library, String>>>,
}

struct Library {
    saved: Vec<Saved>,
    original: Option<Vec<u8>>,
    wrote: Option<String>,
}

impl Editor {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn ready(&self) -> bool {
        self.loaded && !self.busy()
    }
    pub fn start(&mut self, name: &str) {
        self.name = TextEdit::new(name);
        self.description = TextEdit::new("");
        self.tags = TextEdit::new("");
        self.search = TextEdit::new("");
        self.images.clear();
        self.opened = None;
        self.status.clear();
    }
    fn finish(&mut self, result: Result<Library, String>) -> Result<String, String> {
        match result {
            Ok(lib) => {
                self.loaded = true;
                self.original = lib.original;
                self.saved = lib.saved;
                self.status = if let Some(name) = lib.wrote {
                    self.opened = Some(name.clone());
                    tr!("Saved draft · {}", name)
                } else {
                    String::new()
                };
                Ok(self.status.clone())
            }
            Err(why) => {
                self.status = why.clone();
                Err(why)
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let r = match job.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(_) => Err(tr("Draft storage stopped unexpectedly").into()),
            Ok(r) => r,
        };
        self.job = None;
        let _ = self.finish(r);
        true
    }
}

// Store references only. File contents come from the verified settings scan at export.
// Neither the image paths nor the local draft library are included in a shared archive.
type Update = (Vec<Saved>, Option<Vec<u8>>, String);
fn storage(path: &Path, save: Option<Update>) -> Result<Library, String> {
    use std::io::Read;
    let fail = || tr("Could not read the draft library. Your file was left untouched.").to_owned();
    if let Ok(meta) = path.symlink_metadata()
        && (!meta.is_file() || meta.is_symlink())
    {
        return Err(fail());
    }
    if let Some((saved, old, name)) = save {
        let bytes = serde_json::to_vec(&saved).map_err(|_| fail())?;
        if saved.len() > 64 || bytes.len() > BYTES {
            return Err(tr("Draft library full").into());
        }
        match old {
            Some(old) => atomic_file::replace_if(path, &old, &bytes),
            None => atomic_file::create_if_absent(path, &bytes),
        }
        .map_err(|_| tr("Could not save. Refresh the drafts and check folder access."))?;
        return Ok(Library {
            saved,
            original: Some(bytes),
            wrote: Some(name),
        });
    }
    let mut bytes = vec![];
    match std::fs::File::open(path) {
        Ok(file) => {
            file.take(BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| fail())?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Library {
                saved: vec![],
                original: None,
                wrote: None,
            });
        }
        Err(_) => return Err(fail()),
    }
    if bytes.len() > BYTES {
        return Err(fail());
    }
    let saved: Vec<Saved> = serde_json::from_slice(&bytes).map_err(|_| fail())?;
    if saved.len() > 64
        || saved.iter().any(|d| {
            d.images.len() > 6
                || d.name.len() > 160
                || d.description.len() > 4000
                || d.tags.len() > 512
        })
    {
        return Err(fail());
    }
    Ok(Library {
        saved,
        original: Some(bytes),
        wrote: None,
    })
}

pub fn run(app: &mut App, action: &Action) -> Result<String, String> {
    let d = app
        .modpack
        .export
        .as_mut()
        .filter(|d| d.profile.is_none())
        .ok_or_else(|| tr("Open the modpack editor first"))?;
    let e = &mut app.modpack.editor;
    app.modpack.revision += 1;
    if let Action::ModpackDraftEdit { field, value } = action {
        match field.as_str() {
            "name" => e.name = TextEdit::new(value.as_str()),
            "search" => e.search = TextEdit::new(value.as_str()),
            "description" => e.description = TextEdit::new(value.as_str()),
            "tags" => e.tags = TextEdit::new(value.as_str()),
            "image"
                if e.images.len() < 6
                    && !e.images.contains(value)
                    && value.len() <= 4096
                    && Path::new(value)
                        .extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| {
                            matches!(x.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png")
                        }) =>
            {
                e.images.push(value.clone())
            }
            "remove_image" => e.images.retain(|i| i != value),
            // The first image is the pack's cover; another moves to the front.
            "cover" => {
                if let Some(at) = e.images.iter().position(|i| i == value) {
                    let image = e.images.remove(at);
                    e.images.insert(0, image);
                }
            }
            _ => return Err(tr("Choose up to six different PNG or JPEG images").into()),
        }
        return Ok(String::new());
    }
    if e.busy() {
        return Err(tr("Waiting for draft storage").into());
    }
    if !matches!(action, Action::ModpackDraftRefresh) && (d.waiting || !e.loaded) {
        return Err(tr("Wait for drafts and settings to load").into());
    }
    if let Action::ModpackDraftOpen { name } = action {
        let kept = e
            .saved
            .iter()
            .find(|s| &s.name == name)
            .cloned()
            .ok_or_else(|| tr("Draft not found"))?;
        let ranks: HashMap<_, _> = kept.ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
        let mut counts = HashMap::new();
        for pick in &d.picks {
            *counts.entry(&pick.package_id).or_insert(0usize) += 1;
        }
        if ranks.len() != kept.ids.len() || kept.ids.iter().any(|id| counts.get(id) != Some(&1)) {
            return Err(
                tr("A draft mod is missing or ambiguous. Check installed copies first.").into(),
            );
        }
        d.picks
            .sort_by_key(|p| ranks.get(&p.package_id).copied().unwrap_or(usize::MAX));
        for p in &mut d.picks {
            p.on = ranks.contains_key(&p.package_id)
        }
        let files: HashSet<_> = kept.files.into_iter().collect();
        for f in &mut d.files {
            f.on = ranks.contains_key(&f.package_id)
                && files.contains(&(f.package_id.clone(), f.file.clone()))
        }
        e.start(name);
        e.opened = Some(name.clone());
        e.description = TextEdit::new(&kept.description);
        e.tags = TextEdit::new(&kept.tags);
        e.images = kept.images;
        e.status = if files.len() != d.files.iter().filter(|f| f.on).count() {
            tr("Some settings are unavailable. Check the selection.").into()
        } else {
            tr!("Opened {}", name)
        };
        return Ok(e.status.clone());
    }
    let path = app
        .lists
        .own
        .as_ref()
        .ok_or_else(|| tr("Draft storage unavailable"))?
        .join("modpack-drafts.json");
    let save = if matches!(action, Action::ModpackDraftSave) {
        let name = e.name.text.trim().to_owned();
        if name.is_empty()
            || name.len() > 160
            || e.description.text.len() > 4000
            || e.tags.text.len() > 512
        {
            return Err(tr("Enter a name and keep the description and tags short").into());
        }
        let mut saved = e.saved.clone();
        if saved.iter().any(|s| s.name.eq_ignore_ascii_case(&name))
            && e.opened.as_ref() != Some(&name)
        {
            return Err(tr("Choose a new name or open the existing draft first").into());
        }
        saved.retain(|s| s.name != name);
        saved.insert(
            0,
            Saved {
                name: name.clone(),
                description: e.description.text.clone(),
                tags: e.tags.text.clone(),
                images: e.images.clone(),
                ids: d
                    .picks
                    .iter()
                    .filter(|p| p.on)
                    .map(|p| p.package_id.clone())
                    .collect(),
                files: d
                    .files
                    .iter()
                    .filter(|f| f.on && !d.file_locked(f))
                    .map(|f| (f.package_id.clone(), f.file.clone()))
                    .collect(),
            },
        );
        Some((saved, e.original.clone(), name))
    } else {
        // Refresh drops overwrite authority. Reopen a draft to accept external changes.
        e.opened = None;
        e.loaded = false;
        None
    };
    if let Some(wake) = app.waker.clone() {
        let (send, receive) = channel();
        let locale = crate::language::current_locale();
        std::thread::spawn(move || {
            crate::language::install(Some(locale));
            let _ = send.send(storage(&path, save));
            wake();
        });
        e.job = Some(receive);
        e.status = tr("Updating drafts…").into();
        Ok(e.status.clone())
    } else {
        e.finish(storage(&path, save))
    }
}
