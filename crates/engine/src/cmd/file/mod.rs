//! File commands: Save, and the submodules for export, drawings, import, the Shapr3D round trip and measuring.

use std::path::PathBuf;

use serde_json::{Value, json};
use shapecraft_doc::project;

use super::{CommandSpec, always};
use crate::{EngineError, Params, Result, Session};

mod drawing;
mod export;
mod import;
mod measure;
mod shapr;

pub(crate) use shapr::{Followup, OwnHistory, run_followups};

pub(super) fn commands() -> Vec<CommandSpec> {
    let mut v = vec![CommandSpec {
        id: "save",
        label: "Save",
        menu: "File/Save",
        shortcut: Some("⌘S"),
        help: "Save the project folder",
        params: r#"{"path": "/folder"?}  (default: where it was opened from)"#,
        modifies: false,
        enabled: always,
        run: save,
    }];
    v.push(CommandSpec {
        id: "save_older_copy",
        label: "Save a Copy for Older Versions",
        menu: "File/Save a Copy for Older Versions",
        shortcut: None,
        help: "Save the project again as a new one that ShapeCraft 0.14.31 opens. Splines with set handles get more points instead; if the project needs it, the copy's History is one merged step",
        params: r#"{"path": "/new folder"?}  (default: beside the project)"#,
        modifies: false,
        enabled: always,
        run: save_older_copy,
    });
    v.extend(export::commands());
    v.extend(drawing::commands());
    v.extend(import::commands());
    v.extend(measure::commands());
    v
}

fn path_param(p: &Params, key: &str) -> Result<PathBuf> {
    let s = p.str(key)?;
    if s.is_empty() || s.contains('\0') {
        return Err(EngineError::BadParams(format!("'{key}' must be a file path")));
    }
    Ok(PathBuf::from(s))
}

fn save(s: &mut Session, p: &Params) -> Result<Value> {
    let dir = if p.has("path") {
        path_param(p, "path")?
    } else {
        s.path.clone().ok_or_else(|| EngineError::BadParams("'path' is required for a new project".into()))?
    };
    project::save(&s.doc, s.kernel.as_ref(), &dir)?;
    s.path = Some(dir.clone());
    s.dirty = false;
    Ok(json!({ "path": dir }))
}

/// Saves the project as another one that versions from before spline handles open. The one that's open stays as it is.
fn save_older_copy(s: &mut Session, p: &Params) -> Result<Value> {
    let name = format!("{} - older versions", s.doc.name);
    let dir = if p.has("path") {
        path_param(p, "path")?
    } else {
        let beside = s.path.as_deref().and_then(std::path::Path::parent);
        let beside = beside.ok_or_else(|| EngineError::BadParams("'path' is required for a new project".into()))?;
        project::unique_dir(beside, &name)
    };
    if dir.exists() {
        return Err(EngineError::BadParams("there's something at that path already: the copy needs a new folder".into()));
    }
    if s.editing_past() || !s.doc.future.is_empty() {
        return Err(EngineError::NotAvailable("finish the sketch being edited, and move the breakpoint to the end, first".into()));
    }
    let mut copy = s.fork();
    copy.doc.name = name;
    let mut splines = 0;
    let merged = project::version_of(&copy.doc) > project::FILE_VERSION_OLDER;
    if merged {
        splines = copy.doc.sketches.iter_mut().map(shapecraft_doc::Sketch::drop_spline_handles).sum::<usize>();
        copy.refresh_regions();
        copy.merge_steps(true, true)?;
    }
    if project::version_of(&copy.doc) > project::FILE_VERSION_OLDER {
        return Err(EngineError::NotAvailable("this project has something older versions can't open".into()));
    }
    project::save(&copy.doc, copy.kernel.as_ref(), &dir)?;
    Ok(json!({ "path": dir, "merged_history": merged, "splines": splines }))
}
