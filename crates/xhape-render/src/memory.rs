//! What the screens hold in the GPU: how it is measured, and when it is given back.

use std::time::{Duration, Instant};

use xhape_project::graph::MAX_MEDIA_NODES;

use crate::{MAX_DRAW_SLOTS, Screen, SharedGpu};

/// How long what is not drawn keeps its textures. A clip launched again meanwhile finds them there.
const KEPT: Duration = Duration::from_secs(10);

/// The blocks a device takes from the system: 32 to 64 MiB for the GPU, and half of that for what
/// the CPU writes and reads. wgpu's own are four times as big, of which every device keeps one of
/// each kind. A larger texture takes a block of its own, which goes with it. The CPU's largest
/// still holds a 4K RGBA picture, so uploading one takes no block each time.
pub(crate) const BLOCKS: wgpu::MemoryHints = wgpu::MemoryHints::Manual {
    suballocated_device_memory_block_size: 32 << 20..64 << 20,
};

/// Those of the device the UI draws on. Its renderer leaves a small texture beside each picture for
/// as long as it lives, and one alone holds its block: in small ones less is held. A large upload
/// takes a block of its own each time there.
pub(crate) const UI_BLOCKS: wgpu::MemoryHints = wgpu::MemoryHints::Manual {
    suballocated_device_memory_block_size: 16 << 20..16 << 20,
};

/// Since when each picture's slot, and the composition, are not drawn.
pub(crate) struct Idle {
    slots: [Option<Instant>; MAX_DRAW_SLOTS],
    empty: Option<Instant>,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            slots: [None; MAX_DRAW_SLOTS],
            empty: None,
        }
    }
}

/// The places in the YUV converter and among the letters of the media nodes of the graph in `slot`, after the layers'.
pub(crate) fn media_slots(slot: usize) -> std::ops::Range<usize> {
    let first = MAX_DRAW_SLOTS + slot * MAX_MEDIA_NODES;
    first..first + MAX_MEDIA_NODES
}

/// Whether what `since` tells of, `drawn` or not at `now`, has been idle for [`KEPT`].
fn expired(since: &mut Option<Instant>, drawn: bool, now: Instant) -> bool {
    if drawn {
        *since = None;
        return false;
    }
    now.duration_since(*since.get_or_insert(now)) >= KEPT
}

/// The memory a device took for its textures and buffers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuMemory {
    /// What the blocks taken from the system add up to.
    pub reserved: u64,
    /// What the textures and buffers in them use.
    pub used: u64,
}

impl SharedGpu {
    /// What the device holds; `None` when its backend does not say.
    pub fn memory(&self) -> Option<GpuMemory> {
        let report = self.device.generate_allocator_report()?;
        Some(GpuMemory {
            reserved: report.total_reserved_bytes,
            used: report.total_allocated_bytes,
        })
    }
}

impl Screen {
    /// Lets go of the textures of the slots not `drawn` for a while.
    pub(crate) fn release_idle(&mut self, drawn: [bool; MAX_DRAW_SLOTS], now: Instant) {
        for (slot, drawn) in drawn.into_iter().enumerate() {
            if expired(&mut self.idle.slots[slot], drawn, now) {
                self.release_slot(slot);
            }
        }
    }

    /// Lets go of the textures of the composition and of every slot once it has been `empty` for a
    /// while: black needs none, and the next picture makes them again.
    pub(crate) fn release_empty(&mut self, empty: bool, now: Instant) {
        if expired(&mut self.idle.empty, !empty, now)
            && let Some(compose) = &mut self.compose
        {
            compose.release();
            self.idle.empty = None;
            // Nothing is staged from here on, so a slot about to expire would never do it.
            (0..MAX_DRAW_SLOTS).for_each(|slot| self.release_slot(slot));
        }
    }

    /// Lets go of the textures of `slot`. A graph keeps its program, which takes long to make, on
    /// a texture of one pixel.
    fn release_slot(&mut self, slot: usize) {
        let picture = self.pictures[slot].take_if(|p| (p.width, p.height) != (1, 1));
        if let Some(graph) = picture.and_then(|picture| picture.graph) {
            let pixel = wgpu::Extent3d::default();
            self.pictures[slot] = Some(self.picture_texture(pixel, false, Some(graph), None));
        }
        if let Some(yuv) = &mut self.yuv {
            yuv.release(slot);
            media_slots(slot).for_each(|slot| yuv.release(slot));
        }
        if let Some(ycocg) = &mut self.ycocg {
            ycocg.release(slot);
        }
        if let Some(strokes) = &mut self.strokes {
            strokes.release(slot);
        }
        if let Some(letters) = &mut self.letters {
            letters.release(slot);
            media_slots(slot).for_each(|slot| letters.release(slot));
        }
        if let Some(shapes) = &mut self.shapes {
            shapes.release(slot);
        }
        if let Some(people) = &mut self.people {
            people.release(slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Blend, Item, Picture, Pixels, Post};
    use xhape_core::{YuvFormat, YuvMatrix, YuvRange};

    const HD: (u32, u32) = (1920, 1080);

    fn draw(screen: &mut Screen, layers: u64) {
        let format = YuvFormat {
            wide: false,
            every_row: false,
            matrix: YuvMatrix::Bt709,
            range: YuvRange::Limited,
        };
        let planes = vec![90; xhape_core::yuv_len(HD.0, HD.1, format)];
        let items: Vec<_> = (1..=layers)
            .map(|id| {
                Item::Picture(Picture {
                    id,
                    width: HD.0,
                    height: HD.1,
                    pixels: Pixels::Yuv(&planes, format),
                    place: [0.0, 0.0, 1.0, 1.0],
                    projection: None,
                    opacity: 1.0,
                    blend: Blend::Alpha,
                    mixer: None,
                    effects: Default::default(),
                    graph: None,
                    graph_effects: None,
                    nearest: false,
                })
            })
            .collect();
        screen.capture(&items, HD, &Post::default(), 0);
        screen.capture_finish();
    }

    /// How many layers keep a texture and how many keep planes. Not in bytes: OpenGL does not
    /// report them.
    fn held(screen: &Screen) -> (usize, usize) {
        (
            screen.pictures.iter().flatten().count(),
            screen.yuv.as_ref().map_or(0, crate::yuv::Converter::held),
        )
    }

    /// Makes what is idle on `screen` look as if it had been for longer than it is kept.
    fn age(screen: &mut Screen) {
        for since in screen.idle.slots.iter_mut().flatten() {
            *since -= KEPT;
        }
    }

    #[test]
    fn a_layer_not_drawn_for_a_while_should_give_its_textures_back() {
        let mut screen = Screen::offscreen().unwrap();
        draw(&mut screen, 4);
        draw(&mut screen, 1);
        assert_eq!(held(&screen), (4, 4), "kept at first");
        age(&mut screen);
        draw(&mut screen, 1);

        assert_eq!(held(&screen), (1, 1));
    }

    #[test]
    fn an_empty_composition_should_give_everything_back() {
        let mut screen = Screen::offscreen().unwrap();
        draw(&mut screen, 2);
        draw(&mut screen, 0);
        assert_eq!(held(&screen), (2, 2), "kept at first");
        // Only the composition: its slots, a moment behind, must not be left waiting for ever.
        screen.idle.empty = screen.idle.empty.map(|since| since - KEPT);
        draw(&mut screen, 0);

        assert_eq!(held(&screen), (0, 0));
        assert!(!screen.compose.as_ref().is_some_and(|c| c.is_drawn()));
    }

    #[test]
    fn expired_should_wait_and_start_again_when_drawn() {
        let start = Instant::now();
        let mut since = None;
        assert!(!expired(&mut since, false, start));
        assert!(!expired(&mut since, true, start + KEPT));
        assert!(!expired(&mut since, false, start + KEPT));
        assert!(expired(&mut since, false, start + KEPT * 2));
    }
}
