use super::Shared;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Folder {
        /// From the textures' own folder, `/` between parts.
        path: String,
        name: String,
        depth: usize,
        /// At any depth.
        textures: usize,
        open: bool,
    },
    Texture {
        /// Its place among the textures listed.
        at: usize,
        depth: usize,
    },
}

pub fn is_in(name: &str, folder: &str) -> bool {
    let rest = name.strip_prefix(folder);
    rest.is_some_and(|rest| rest.starts_with('/'))
}

/// The folders a texture is in, the outermost first.
fn folders_of(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(at, _)| &name[..at])
}

pub fn every_folder(textures: &[Shared]) -> BTreeSet<String> {
    let all = textures.iter().flat_map(|t| folders_of(&t.name));
    all.map(str::to_string).collect()
}

/// A folder's own textures, then those of each folder in it: the order `rows` needs.
pub(super) fn order(one: &str, other: &str) -> Ordering {
    let parted = |name| str::rsplit_once(name, '/').unwrap_or(("", name));
    let ((one, file), (other, other_file)) = (parted(one), parted(other));
    let folders = one.split('/').cmp(other.split('/'));
    folders.then_with(|| file.cmp(other_file))
}

pub fn rows(textures: &[Shared], closed: &BTreeSet<String>) -> Vec<Row> {
    let mut counts = HashMap::<&str, usize>::new();
    for folder in textures.iter().flat_map(|t| folders_of(&t.name)) {
        *counts.entry(folder).or_default() += 1;
    }
    let mut rows = Vec::new();
    let mut before = "";
    for (at, texture) in textures.iter().enumerate() {
        let mut depth = 0;
        let mut hidden = false;
        for path in folders_of(&texture.name) {
            let open = !closed.contains(path);
            if !hidden && !is_in(before, path) {
                rows.push(Row::Folder {
                    path: path.to_string(),
                    name: path.rsplit('/').next().unwrap_or(path).to_string(),
                    depth,
                    textures: counts[path],
                    open,
                });
            }
            hidden |= !open;
            depth += 1;
        }
        if !hidden {
            rows.push(Row::Texture { at, depth });
        }
        before = &texture.name;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(rows: &[Row], textures: &[Shared]) -> Vec<String> {
        let told = rows.iter().map(|row| match row {
            Row::Folder {
                name,
                depth,
                textures,
                open,
                ..
            } => {
                let mark = if *open { "v" } else { ">" };
                format!("{}{mark} {name} {textures}", " ".repeat(*depth))
            }
            Row::Texture { at, depth } => {
                format!("{}{}", " ".repeat(*depth), textures[*at].name)
            }
        });
        told.collect()
    }

    #[test]
    fn textures_are_listed_under_their_folders_which_close() {
        let mut names = [
            "things/building/door",
            "things-old/rock",
            "things/wall",
            "things/building/linked/pipe",
            "loose",
        ];
        names.sort_by(|one, other| order(one, other));
        let textures = names.map(|name| Shared {
            name: name.into(),
            ..Shared::default()
        });
        let closed = |folders: &[&str]| folders.iter().map(|f| f.to_string()).collect();
        assert_eq!(
            told(&rows(&textures, &closed(&[])), &textures),
            [
                "loose",
                "v things 3",
                " things/wall",
                " v building 2",
                "  things/building/door",
                "  v linked 1",
                "   things/building/linked/pipe",
                "v things-old 1",
                " things-old/rock",
            ]
        );
        assert_eq!(
            told(&rows(&textures, &closed(&["things/building"])), &textures),
            [
                "loose",
                "v things 3",
                " things/wall",
                " > building 2",
                "v things-old 1",
                " things-old/rock",
            ]
        );
        let all = rows(&textures, &every_folder(&textures));
        assert_eq!(
            told(&all, &textures),
            ["loose", "> things 3", "> things-old 1"]
        );
    }
}
