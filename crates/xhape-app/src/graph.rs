//! The Graph Editor: the built-in catalog and presets, the draft operations the canvas asks for,
//! the library of graphs and macros in the open VJ project, import and export, and the pictures of
//! the preview and the node thumbnails ([`preview`]).

pub mod canvas;
mod preview;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use uuid::Uuid;
use xhape_core::patience;
use xhape_project::graph::{
    CanvasEdit, CanvasEditResult, Library, Macro, Node, NodeKind, Patch, PatchKind, ScopeView,
    Spec, effect_presets, generator_presets, invalid, mixer_presets,
};
use xhape_project::{ProjectMode, Result, Session};

use crate::{App, Event};

pub use preview::{Preview, Thumbnails};

#[derive(Serialize)]
pub struct Catalog {
    nodes: Vec<Spec>,
    presets: &'static [Patch],
    /// The mixer graphs built in, which a layer, a group or a transition is mixed with.
    #[serde(rename = "mixerPresets")]
    mixer_presets: &'static [Patch],
    /// The effect graphs built in, which an effects stack can hold.
    #[serde(rename = "effectPresets")]
    effect_presets: &'static [Patch],
    /// The code a Shader node runs until it is given its own.
    #[serde(rename = "defaultShader")]
    default_shader: &'static str,
}

pub fn graph_catalog() -> Catalog {
    Catalog {
        nodes: NodeKind::catalog().collect(),
        presets: generator_presets(),
        mixer_presets: mixer_presets(),
        effect_presets: effect_presets(),
        default_shader: xhape_project::graph::shader::DEFAULT_SHADER,
    }
}

pub fn graph_copy_preset(id: &str) -> Result<Patch> {
    let mut patch = generator_presets()
        .iter()
        .chain(mixer_presets())
        .chain(effect_presets())
        .find(|patch| patch.id == id)
        .cloned()
        .ok_or_else(|| invalid("the built-in graph preset is missing"))?;
    patch.id = Uuid::new_v4().to_string();
    Ok(patch)
}

pub fn graph_template(kind: PatchKind) -> Patch {
    let node = Node {
        id: Uuid::new_v4().to_string(),
        kind: match kind {
            PatchKind::Generator => NodeKind::Color,
            PatchKind::Effect | PatchKind::Mixer => NodeKind::InputA,
        },
        x: 48.0,
        y: 48.0,
        values: BTreeMap::new(),
        code: None,
        media: None,
    };
    Patch {
        id: Uuid::new_v4().to_string(),
        name: String::new(),
        kind,
        duration: xhape_project::vj::DEFAULT_DURATION,
        output: node.id.clone(),
        comments: Vec::new(),
        groups: Vec::new(),
        exposed: Vec::new(),
        nodes: vec![node],
        edges: Vec::new(),
    }
}

pub fn graph_validate(patch: &Patch) -> Result<()> {
    xhape_render::validate_graph(patch)
}

/// The kinds of node that can be added with the output of `from` wired into them, for the search
/// a wire dropped on empty canvas opens.
pub fn graph_connectable(patch: &Patch, from: &str) -> Result<Vec<NodeKind>> {
    patch.connectable(from)
}

/// A video or image of the project's media, which a media node can show.
#[derive(Serialize)]
pub struct MediaAsset {
    pub id: String,
    pub name: String,
}

/// A draft and the project's macros, as a macro command answers.
#[derive(Serialize)]
pub struct MacroSaved {
    pub patch: Patch,
    pub macros: Vec<Macro>,
    #[serde(skip)]
    pub previous: Option<Patch>,
    #[serde(skip)]
    pub persisted: Option<Patch>,
}

impl App {
    pub fn graph_project(&self) -> Result<Option<String>> {
        self.run(|session| {
            Ok(session
                .project_state()
                .filter(|s| s.project.mode == ProjectMode::Vj)
                .map(|s| s.project.meta.id))
        })
    }

    pub fn graph_patches(&self) -> Result<Vec<Patch>> {
        self.run(|s| {
            Ok(s.project_state()
                .map(|s| s.project.vj.graphs.patches)
                .unwrap_or_default())
        })
    }

    /// The project's videos and images, for the picker of a media node.
    pub fn graph_media_assets(&self) -> Result<Vec<MediaAsset>> {
        self.run(|s| {
            Ok(s.project_state()
                .map(|s| {
                    s.project
                        .videos
                        .into_iter()
                        .filter(|asset| !asset.is_sound())
                        .map(|asset| MediaAsset {
                            id: asset.id,
                            name: asset.name,
                        })
                        .collect()
                })
                .unwrap_or_default())
        })
    }

    pub fn graph_active(&self) -> Result<BTreeMap<PatchKind, String>> {
        self.run(|s| {
            Ok(s.project_state()
                .map(|s| s.project.vj.graphs.active)
                .unwrap_or_default())
        })
    }

    /// The macros of the open VJ project's graph library.
    fn project_macros(&self) -> Result<Vec<Macro>> {
        self.run(|s| Ok(macros_of(s)))
    }

    pub fn graph_canvas_edit(
        &self,
        patch: Patch,
        selected: Vec<String>,
        edit: CanvasEdit,
        scope: Option<String>,
    ) -> Result<CanvasEditResult> {
        // The library is only asked for by an edit that inserts a macro: a drag must not copy it.
        let macros = if edit.macro_id().is_some() {
            self.project_macros()?
        } else {
            Vec::new()
        };
        patch.edit_canvas_in(selected, edit, &macros, scope.as_deref())
    }

    /// What the canvas draws of the draft: its top level, or the inside of the subgraph `scope`.
    pub fn graph_view(&self, patch: Patch, scope: Option<String>) -> Result<ScopeView> {
        let macros = self.project_macros()?;
        patch.view(scope.as_deref(), &macros)
    }

    pub fn graph_macros(&self) -> Result<Vec<Macro>> {
        self.project_macros()
    }

    /// Makes the subgraph `group` of the draft a macro, or updates the one it is linked to.
    pub fn graph_macro_save(
        &self,
        mut patch: Patch,
        group: &str,
        name: String,
        project_id: Option<String>,
    ) -> Result<MacroSaved> {
        self.run(|session| {
            let mut macros = Vec::new();
            let mut previous = None;
            let mut persisted = None;
            self.change(session, project_id, |library| {
                previous = library
                    .patches
                    .iter()
                    .find(|saved| saved.id == patch.id)
                    .cloned();
                library.save_macro(&mut patch, group, name)?;
                macros.clone_from(&library.macros);
                persisted = library
                    .patches
                    .iter()
                    .find(|saved| saved.id == patch.id)
                    .cloned();
                Ok(())
            })?;
            Ok(MacroSaved {
                patch,
                macros,
                previous,
                persisted,
            })
        })
    }

    pub fn graph_macro_rename(
        &self,
        id: &str,
        name: String,
        project_id: Option<String>,
    ) -> Result<Vec<Macro>> {
        self.run(|session| {
            self.change(session, project_id, |library| {
                library.rename_macro(id, name)
            })?;
            Ok(macros_of(session))
        })
    }

    /// Removes a macro; the copies of it stay as plain subgraphs.
    pub fn graph_macro_remove(&self, id: &str, project_id: Option<String>) -> Result<Vec<Macro>> {
        self.run(|session| {
            self.change(session, project_id, |library| library.remove_macro(id))?;
            Ok(macros_of(session))
        })
    }

    pub fn graph_import(&self, path: &Path) -> Result<Patch> {
        let macros = self.project_macros()?;
        let mut patch = if is_isf(path) {
            read_isf(path)?
        } else {
            xhape_project::graph::read(path)?
        };
        xhape_render::validate_graph(&patch)?;
        patch.id = Uuid::new_v4().to_string();
        patch.strip_dangling_links(&macros);
        Ok(patch)
    }

    pub fn graph_export(&self, path: PathBuf, patch: &Patch) -> Result<()> {
        xhape_render::validate_graph(patch)?;
        xhape_project::graph::write(&path, patch)
    }

    /// Applies an edit to the graph library of the open VJ project, and tells the editors.
    fn change(
        &self,
        session: &mut Session,
        project_id: Option<String>,
        edit: impl FnOnce(&mut Library) -> Result<()>,
    ) -> Result<()> {
        let state = session.change(|project, _| {
            if project.mode != ProjectMode::Vj || project_id.is_some_and(|id| id != project.meta.id)
            {
                return Err(invalid("the VJ project for this graph is no longer open"));
            }
            edit(&mut project.vj.graphs)?;
            // What clips, effects, mappings and links keep of a graph's controls follows the graph.
            xhape_project::vj_graph::tidy(&mut project.vj);
            xhape_project::vj_mapping::prune(&mut project.vj);
            xhape_render::validate_graph_library(&project.vj.graphs)
        })?;
        let events = self.events();
        events.emit(Event::GraphPatchesChanged(
            state.project.vj.graphs.patches.clone(),
        ));
        events.emit(Event::GraphMacrosChanged(
            state.project.vj.graphs.macros.clone(),
        ));
        events.emit(Event::GraphProjectChanged(Box::new(state)));
        Ok(())
    }

    pub fn graph_save(
        &self,
        mut patch: Patch,
        expected: Option<Patch>,
        project_id: Option<String>,
    ) -> Result<Patch> {
        xhape_render::validate_graph(&patch)?;
        // Timed off the session's lock, which a save holds, and before it: a refused save changes
        // nothing, so the clips keep drawing the graph they had.
        if patch.nodes.iter().any(|node| node.kind == NodeKind::Shader) {
            let size = crate::video::output::composition_size(&self.session, &self.video_probes);
            // A shader that never ends keeps the card, so the time it is given has an end too.
            let timed = patch.clone();
            let time = patience::ask("the graphics card", SLOWEST, move || {
                xhape_render::time_generator(&timed, PROBE)
            });
            cost_gate(&patch, size, |_| time.unwrap_or(Some(SLOWEST)))?;
        }
        self.run(|session| {
            self.change(session, project_id, |library| {
                patch.strip_dangling_links(&library.macros);
                let current = library.patches.iter_mut().find(|p| p.id == patch.id);
                if current.as_deref() != expected.as_ref() {
                    return Err(invalid("the graph changed while you were editing it"));
                }
                match current {
                    Some(current) => *current = patch.clone(),
                    None => library.patches.push(patch.clone()),
                }
                Ok(())
            })?;
            Ok(patch)
        })
    }

    pub fn graph_remove(
        &self,
        id: &str,
        expected: &Patch,
        project_id: Option<String>,
    ) -> Result<()> {
        self.run(|session| {
            self.change(session, project_id, |library| {
                if library.patches.iter().find(|p| p.id == id) != Some(expected) {
                    return Err(invalid("the graph changed while you were editing it"));
                }
                library.patches.retain(|p| p.id != id);
                library.active.retain(|_, active| active != id);
                Ok(())
            })
        })
    }

    pub fn graph_activate(&self, id: &str, project_id: Option<String>) -> Result<()> {
        self.run(|session| {
            self.change(session, project_id, |library| {
                let patch = library
                    .patches
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| invalid("the graph is no longer in the project"))?;
                if patch.kind != PatchKind::Mixer {
                    return Err(invalid(
                        "only mixer graphs can be assigned to the composition",
                    ));
                }
                xhape_render::validate_graph(patch)?;
                library.active.insert(patch.kind, id.to_owned());
                Ok(())
            })
        })
    }

    pub fn graph_deactivate(&self, kind: PatchKind, project_id: Option<String>) -> Result<()> {
        self.run(|session| {
            self.change(session, project_id, |library| {
                library.active.remove(&kind);
                Ok(())
            })
        })
    }

    /// The picture of the editor's preview of `patch`: its width and height as two little-endian
    /// u16, then its RGBA pixels; one byte when the show has nothing to feed it yet, and no bytes
    /// while the GPU has not answered.
    pub fn graph_preview(&self, patch: Patch, show_input: bool) -> Result<Vec<u8>> {
        preview::preview(self, patch, show_input, false).map(crate::video::MonitorFrame::pixels)
    }

    /// A small picture of one node of the draft, as the preview would show it with that node as the
    /// output: the thumbnails on the canvas. The picture is as `graph_preview` gives it.
    pub fn graph_thumbnail(&self, patch: Patch, node: String, show_input: bool) -> Result<Vec<u8>> {
        preview::thumbnail(self, patch, node, show_input, false)
            .map(crate::video::MonitorFrame::pixels)
    }

    /// Native graph editor preview, drawn on the shared GPU when available.
    pub fn graph_preview_frame(
        &self,
        patch: Patch,
        show_input: bool,
        textured: bool,
    ) -> Result<crate::video::MonitorFrame> {
        preview::preview(self, patch, show_input, textured)
    }

    /// Native graph editor thumbnail for one image-producing node.
    pub fn graph_thumbnail_frame(
        &self,
        patch: Patch,
        node: String,
        show_input: bool,
        textured: bool,
    ) -> Result<crate::video::MonitorFrame> {
        preview::thumbnail(self, patch, node, show_input, textured)
    }
}

fn macros_of(session: &Session) -> Vec<Macro> {
    session
        .grid_ref()
        .map(|vj| vj.graphs.macros.clone())
        .unwrap_or_default()
}

/// An Interactive Shader Format file: `.fs`, `.frag` or `.isf`.
fn is_isf(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["fs", "frag", "isf"]
                .iter()
                .any(|isf| ext.eq_ignore_ascii_case(isf))
        })
}

fn read_isf(path: &Path) -> Result<Patch> {
    use std::io::Read as _;
    const MAX_FILE: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid("the shader file is too large"));
    }
    let source =
        String::from_utf8(bytes).map_err(|_| invalid("the shader file is not UTF-8 text"))?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("shader");
    xhape_render::isf::import(&source, stem).map_err(invalid)
}

/// The size a graph with a Shader node is timed at: the editor preview's, never the composition's.
const PROBE: (u32, u32) = (384, 216);
/// The longest a frame of the composition may take to draw, estimated from the probe, and the
/// longest the probe itself may take, in milliseconds.
const MAX_FRAME_MS: f64 = 40.0;
const MAX_PROBE_MS: f64 = 20.0;

/// How long compiling and timing a graph may take; one that needs more counts as taking all of it.
const SLOWEST: std::time::Duration = std::time::Duration::from_secs(20);

/// Refuses a graph with a shader too slow to draw at video rate: `time` draws it once at [`PROBE`]
/// size (`None` without a GPU, which passes), and the time is scaled by the pixels of `size`, the
/// composition. The error holds its numbers as `shader too slow (N ms a frame at WxH, limit L ms)`,
/// which the editor words in the user's language.
fn cost_gate(
    patch: &Patch,
    size: (u32, u32),
    time: impl Fn(&Patch) -> Option<std::time::Duration>,
) -> Result<()> {
    let Some(probe) = time(patch).map(|took| took.as_secs_f64() * 1000.0) else {
        return Ok(());
    };
    let scale = f64::from(size.0) * f64::from(size.1) / (f64::from(PROBE.0) * f64::from(PROBE.1));
    let estimate = probe * scale;
    if estimate <= MAX_FRAME_MS && probe <= MAX_PROBE_MS {
        return Ok(());
    }
    Err(invalid(format!(
        "shader too slow ({:.0} ms a frame at {}x{}, limit {MAX_FRAME_MS:.0} ms)",
        estimate.max(probe),
        size.0,
        size.1
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn gate(probe: Option<u64>, size: (u32, u32)) -> Result<()> {
        let patch = graph_template(PatchKind::Generator);
        cost_gate(&patch, size, |_| probe.map(Duration::from_millis))
    }

    #[test]
    fn a_shader_is_refused_when_its_estimate_at_the_composition_is_over_the_limit() {
        // 384 x 216 is 1/25 of 1920 x 1080: 5 ms there is 125 ms here.
        let error = gate(Some(5), (1920, 1080)).unwrap_err().to_string();
        assert!(
            error.contains("shader too slow (125 ms a frame at 1920x1080, limit 40 ms)"),
            "{error}"
        );
        gate(Some(1), (1920, 1080)).unwrap();
        // The probe alone over 20 ms is refused, even for a small composition.
        assert!(gate(Some(21), (384, 216)).is_err());
        gate(Some(20), (384, 216)).unwrap();
        // No GPU, nothing to time.
        gate(None, (1920, 1080)).unwrap();
    }
}
