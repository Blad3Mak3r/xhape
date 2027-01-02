//! The videos of the clips: reading them, their posters and the waveform of the selected one.

use super::*;

/// How many videos are read at once. Each holds a decoder with its pictures, and a show can have hundreds.
const READERS: usize = 3;

impl VjEditor {
    /// As in the web inspector, read a video's waveform only when its transport is first shown.
    pub(super) fn load_transport_wave(&self) {
        use xhape_app::timeline_view::tiles::{Peaks, TileReq, draw_transport_wave, draw_wave};

        if !self.inspector.borrow().transport_visible() {
            return;
        }
        let asset = {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let Some((_, clip)) = state
                .selection
                .clip
                .as_deref()
                .and_then(|id| project.vj.find_clip(id))
            else {
                return;
            };
            let Some(asset) = project
                .videos
                .iter()
                .find(|asset| asset.id == clip.asset)
                .cloned()
            else {
                return;
            };
            if !state.library.ready.contains(&asset.id)
                || state.library.offline.contains(&asset.id)
                || state.transport_waves.contains_key(&asset.id)
            {
                return;
            }
            state.transport_waves.insert(asset.id.clone(), None);
            asset
        };
        let id = asset.id.clone();
        self.background(
            move |app| match app.vj_transport_peaks(&asset) {
                Ok(Some(values)) => {
                    // Over a filmstrip the wave lets the pictures through; a sound has none.
                    let draw = if asset.is_sound() {
                        draw_wave
                    } else {
                        draw_transport_wave
                    };
                    let req = TileReq::Wave {
                        asset: asset.id,
                        x0: 0,
                        x1: 512,
                        height: 44,
                        scale: 1,
                        px_per_second: 512.0f64.to_bits(),
                        start_seconds: 0.0f64.to_bits(),
                        color: [198, 243, 165],
                    };
                    let tile = draw(
                        &Peaks {
                            per_second: 512,
                            values,
                        },
                        &req,
                    );
                    (true, Some(tile))
                }
                Ok(None) => (false, None),
                Err(err) => {
                    log::warn!("could not draw VJ waveform for {}: {err}", asset.name);
                    (app.vj_has_audio(&asset.id), None)
                }
            },
            move |editor, (has_audio, tile)| {
                let wave = has_audio.then(|| {
                    tile.map(|tile| crate::vj::picture(tile.width, tile.height, &tile.rgba))
                        .unwrap_or_default()
                });
                editor.state.borrow_mut().transport_waves.insert(id, wave);
                editor.refresh();
            },
        );
    }

    /// The videos whose codec decodes forward only, which the inspector warns about for reverse and fast play.
    pub(super) fn heavy_videos(
        &self,
        project: &xhape_project::Project,
    ) -> std::collections::HashSet<String> {
        let probes = self.app.video_probes();
        project
            .videos
            .iter()
            .filter(|video| {
                probes
                    .probed(&video.id)
                    .is_some_and(|probe| probe.forward_only())
            })
            .map(|video| video.id.clone())
            .collect()
    }

    /// Reads the videos of the show that were not yet, a few at a time: probing, thumbnails and the sound, as the
    /// loading bar of their clips shows. Which are offline is found off the UI thread: a drive may not answer.
    pub(super) fn load_media(self: &Rc<Self>) {
        let ticket = self.media_ticket.get().wrapping_add(1);
        self.media_ticket.set(ticket);
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |_| {
                xhape_project::media::offline_ids(&project)
                    .into_iter()
                    .collect()
            },
            move |editor, offline| {
                if editor.media_ticket.get() == ticket {
                    editor.load_online(offline);
                }
            },
        );
    }

    fn load_online(self: &Rc<Self>, offline: HashSet<String>) {
        {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let videos = project.videos.clone();
            let changed = state.library.offline != offline;
            state.library.offline = offline;
            if changed {
                self.changed();
            }
            let todo: Vec<String> = videos
                .into_iter()
                .map(|video| video.id)
                .filter(|id| {
                    !state.library.offline.contains(id)
                        && !state.library.ready.contains(id)
                        && !state.library.failed.contains(id)
                        && !state.loading.contains(id)
                })
                .collect();
            state.loading.extend(todo.iter().cloned());
            if !todo.is_empty() {
                let data = self.data();
                data.set_total(data.get_total() + todo.len() as i32);
                data.set_remaining(state.loading.len() as i32);
            }
            state.waiting.extend(todo);
        }
        self.load_posters();
        self.read_waiting();
    }

    /// Starts reading the videos that wait, up to [`READERS`] at once; each that ends calls this again.
    fn read_waiting(self: &Rc<Self>) {
        loop {
            let asset = {
                let mut state = self.state.borrow_mut();
                if state.loading.len() - state.waiting.len() >= READERS {
                    return;
                }
                let Some(id) = state.waiting.pop_front() else {
                    return;
                };
                // As the project has it now: it may have been relinked, or removed, while it waited.
                let asset = state
                    .document
                    .project()
                    .videos
                    .iter()
                    .find(|v| v.id == id)
                    .cloned();
                if asset.is_none() {
                    self.load_ended(&mut state, &id);
                }
                asset
            };
            let Some(asset) = asset else { continue };
            let id = asset.id.clone();
            self.background(
                move |app| {
                    let read = || {
                        app.video_probe(&asset).map_err(|err| err.to_string())?;
                        let strip = app
                            .video_thumbnails_jpeg(&asset)
                            .ok()
                            .and_then(|(meta, jpeg)| strip_of(&meta, &jpeg));
                        app.vj_prepare_sound(&asset);
                        Ok(strip.map(Arc::new))
                    };
                    // A file that breaks its decoder must give its turn to the next all the same.
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
                        .unwrap_or_else(|_| Err("its decoder panicked".into()))
                },
                move |editor, read| {
                    editor.media_read(&id, read);
                    editor.read_waiting();
                },
            );
        }
    }

    /// Reads, in one thread, the pictures chosen for clips that were not yet; the automatic ones show meanwhile.
    pub(super) fn load_posters(self: &Rc<Self>) {
        let todo: Vec<(VideoAsset, f32)> = {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let wanted: Vec<(VideoAsset, f32)> = project
                .vj
                .layers
                .iter()
                .flat_map(|layer| &layer.clips)
                .filter_map(|clip| Some((clip.asset.as_str(), clip.thumbnail?)))
                .filter(|(asset, at)| {
                    !state.library.offline.contains(*asset)
                        && !state
                            .library
                            .posters
                            .contains_key(&((*asset).to_owned(), at.to_bits()))
                })
                .filter_map(|(asset, at)| {
                    let video = project.videos.iter().find(|video| video.id == asset)?;
                    Some((video.clone(), at))
                })
                .collect();
            for (video, at) in &wanted {
                state
                    .library
                    .posters
                    .insert((video.id.clone(), at.to_bits()), None);
            }
            wanted
        };
        if todo.is_empty() {
            return;
        }
        self.background(
            move |app| {
                todo.into_iter()
                    .filter_map(|(video, at)| {
                        let strip = app
                            .video_poster_jpeg(&video, Some(at))
                            .inspect_err(|err| log::warn!("a thumbnail was not read: {err}"))
                            .ok()
                            .and_then(|(meta, jpeg)| strip_of(&meta, &jpeg))?;
                        Some(((video.id, at.to_bits()), Some(Arc::new(strip))))
                    })
                    .collect::<Vec<_>>()
            },
            |editor, read| {
                editor.state.borrow_mut().library.posters.extend(read);
                editor.changed();
                editor.refresh();
            },
        );
    }

    /// One video less to read, which the bar of the whole show tells.
    fn load_ended(&self, state: &mut State, asset: &str) {
        state.loading.remove(asset);
        self.data().set_remaining(state.loading.len() as i32);
        if state.loading.is_empty() {
            self.data().set_total(0);
        }
    }

    /// A video was read, or could not be.
    pub(super) fn media_read(
        self: &Rc<Self>,
        asset: &str,
        read: Result<Option<Arc<xhape_app::timeline_view::tiles::Strip>>, String>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            self.load_ended(&mut state, asset);
            match read {
                Ok(strip) => {
                    if let Some(strip) = strip {
                        state.library.strips.insert(asset.to_owned(), strip);
                    }
                    state.library.ready.insert(asset.to_owned());
                }
                Err(err) => {
                    log::warn!("the video {asset} was not read: {err}");
                    state.library.failed.insert(asset.to_owned());
                }
            }
        }
        self.changed();
        self.refresh();
    }

    /// The backend says how far it is with a file.
    pub fn media_progress(&self, progress: &MediaProgress) {
        self.state.borrow_mut().library.progress.update(
            &progress.asset,
            progress.stage,
            progress.fraction,
            progress.done,
        );
        self.refresh();
    }
}
