use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::Deserialize;
use windows_sys::Win32::Foundation::POINT;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    Loop,
    Once,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    idle: String,
    fallback: Source,
    actions: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    label: String,
    path: PathBuf,
    canvas: [u32; 2],
    foot: [u32; 2],
    playback: Playback,
    next: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub canvas: [u32; 2],
    pub foot: [u32; 2],
}

impl Source {
    fn resolve(mut self, directory: &Path, extension: &str) -> Result<Self, String> {
        let [width, height] = self.canvas;
        let [x, y] = self.foot;
        if width == 0 || height == 0 || x > width || y > height || width.max(height) > 8192 {
            return Err(format!(
                "{}: invalid canvas or foot anchor",
                self.path.display()
            ));
        }
        if self.path.extension().and_then(|value| value.to_str()) != Some(extension)
            || self
                .path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(format!(
                "{}: expected a relative .{extension} asset path",
                self.path.display()
            ));
        }
        self.path = directory.join(self.path);
        Ok(self)
    }

    pub fn anchor(&self, size: u32) -> POINT {
        let [width, height] = self.canvas;
        let longest = width.max(height);
        let scale = |value| (value * size + longest / 2) / longest;
        POINT {
            x: ((size - scale(width).max(1)) / 2 + scale(self.foot[0])) as i32,
            y: (size - scale(height).max(1) + scale(self.foot[1])) as i32,
        }
    }
}

pub struct Action {
    pub id: String,
    pub label: String,
    pub source: Source,
    pub playback: Playback,
    pub next: Option<usize>,
}

pub struct Catalog {
    pub actions: Vec<Action>,
    pub idle: usize,
    pub fallback: Source,
}

impl Catalog {
    pub fn load(path: &Path) -> Result<Self, String> {
        let result = (|| {
            let bytes = fs::read(path).map_err(|error| error.to_string())?;
            let manifest: Manifest =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            Self::resolve(manifest, path.parent().expect("manifest file has a parent"))
        })();
        result.map_err(|error| format!("{}: {error}", path.display()))
    }

    fn resolve(manifest: Manifest, directory: &Path) -> Result<Self, String> {
        let mut indexes = HashMap::with_capacity(manifest.actions.len());
        for (index, entry) in manifest.actions.iter().enumerate() {
            if entry.id.is_empty()
                || entry.label.trim().is_empty()
                || indexes.insert(entry.id.as_str(), index).is_some()
            {
                return Err(format!(
                    "empty label or empty/duplicate action ID: {}",
                    entry.id
                ));
            }
        }
        let idle = *indexes
            .get(manifest.idle.as_str())
            .ok_or("idle action is missing")?;
        if manifest.actions[idle].playback != Playback::Loop {
            return Err("idle action must loop".into());
        }
        let mut actions = Vec::with_capacity(manifest.actions.len());
        for entry in &manifest.actions {
            let next = match &entry.next {
                Some(id) if entry.playback == Playback::Once => Some(
                    *indexes
                        .get(id.as_str())
                        .ok_or_else(|| format!("{}: unknown next action {id}", entry.id))?,
                ),
                Some(_) => return Err(format!("{}: only a one-shot action takes next", entry.id)),
                None => None,
            };
            let source = Source {
                path: entry.path.clone(),
                canvas: entry.canvas,
                foot: entry.foot,
            }
            .resolve(directory, "webm")?;
            actions.push(Action {
                id: entry.id.clone(),
                label: entry.label.clone(),
                source,
                playback: entry.playback,
                next,
            });
        }
        Ok(Self {
            actions,
            idle,
            fallback: manifest.fallback.resolve(directory, "png")?,
        })
    }

    pub fn after(&self, index: usize) -> usize {
        let action = &self.actions[index];
        match action.playback {
            Playback::Loop => index,
            Playback::Once => action.next.unwrap_or(self.idle),
        }
    }
}
