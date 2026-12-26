//! Cuts the people out of a live picture with no green screen. A [`Cutout`] takes the pictures of one
//! source on a thread of its own and keeps only the newest one done, with everything that is not a
//! person transparent.
//!
//! It needs a graphics card and the libraries that come with Xhape (see `engine`). Without them
//! [`failure`] says why, and the source is shown whole. Nothing here logs.

mod engine;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use engine::Model;
pub use engine::turn_telemetry_off;

/// The pixels of the picture the model sees, as many as 512x288 has: more take longer than a frame.
const SEEN: f64 = 512.0 * 288.0;
/// The model halves the picture four times, so its sides are multiples of this.
const STEP: f64 = 16.0;

/// One picture, packed RGBA (rows without padding, straight alpha).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The source's own number for it.
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// Makes the picture to cut, off the thread that offers it.
type Offered = Box<dyn FnOnce() -> Picture + Send>;

#[derive(Default)]
struct Slot {
    /// The newest picture offered, which replaces one not started yet.
    offered: Option<Offered>,
    /// The index of the last picture offered.
    last: Option<u64>,
    done: Option<Arc<Picture>>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    wake: Condvar,
}

impl Shared {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why nobody can be cut out on this computer, once it is known.
static FAILURE: Mutex<Option<String>> = Mutex::new(None);

/// Why nobody can be cut out on this computer; `None` while it works or has not been tried.
pub fn failure() -> Option<String> {
    FAILURE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The people of one live source, cut out on a thread that ends when this is dropped.
pub struct Cutout {
    shared: Arc<Shared>,
}

impl Default for Cutout {
    fn default() -> Self {
        Self::start()
    }
}

impl Cutout {
    pub fn start() -> Self {
        let shared = Arc::new(Shared::default());
        let spawned = thread::Builder::new().name("xhape-cutout".into()).spawn({
            let shared = Arc::clone(&shared);
            move || work(&shared)
        });
        if let Err(error) = spawned {
            fail(error.to_string());
        }
        Self { shared }
    }

    /// Gives it the picture `index` of the source, which `picture` makes, unless it has it already.
    pub fn offer(&self, index: u64, picture: impl FnOnce() -> Picture + Send + 'static) {
        let mut slot = self.shared.slot();
        if slot.last != Some(index) {
            slot.last = Some(index);
            slot.offered = Some(Box::new(picture));
            self.shared.wake.notify_one();
        }
    }

    /// The newest picture done, `None` until the first.
    pub fn latest(&self) -> Option<Arc<Picture>> {
        self.shared.slot().done.clone()
    }
}

impl Drop for Cutout {
    fn drop(&mut self) {
        self.shared.slot().closed = true;
        self.shared.wake.notify_one();
    }
}

fn fail(why: String) {
    *FAILURE.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
}

fn work(shared: &Shared) {
    let mut model: Option<Model> = None;
    loop {
        let offered = {
            let mut slot = shared.slot();
            loop {
                if slot.closed {
                    return;
                }
                if let Some(offered) = slot.offered.take() {
                    break offered;
                }
                slot = shared
                    .wake
                    .wait(slot)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let picture = offered();
        if picture.rgba.len() != picture.width as usize * picture.height as usize * 4
            || picture.rgba.is_empty()
        {
            continue;
        }
        match cut(&mut model, &picture) {
            Ok(done) => shared.slot().done = Some(Arc::new(done)),
            Err(why) => return fail(why),
        }
    }
}

/// `picture` with only its people, by `model`, which is made again when the shape changes.
fn cut(model: &mut Option<Model>, picture: &Picture) -> Result<Picture, String> {
    let size = seen(picture.width, picture.height);
    let model = match model {
        Some(model) if model.size == size => model,
        slot => slot.insert(Model::new(size)?),
    };
    shrink(picture, size, &mut model.picture);
    let mask = model.run()?;
    Ok(Picture {
        rgba: masked(picture, mask, size),
        ..*picture
    })
}

/// The size the model sees a picture of `width` by `height` at: its shape, whatever its size.
fn seen(width: u32, height: u32) -> (u32, u32) {
    // A stranger shape than 4:1 is squeezed into it.
    let shape = (f64::from(width) / f64::from(height)).clamp(0.25, 4.0);
    let side = |length: f64| ((length / STEP).round() * STEP) as u32;
    (side((SEEN * shape).sqrt()), side((SEEN / shape).sqrt()))
}

/// Writes `picture` shrunk to `size` in `out`: all the red, then the green, then the blue, 0 to 1.
fn shrink(picture: &Picture, size: (u32, u32), out: &mut [f32]) {
    let (from_w, from_h) = (picture.width as usize, picture.height as usize);
    let (w, h) = (size.0 as usize, size.1 as usize);
    let edge = |at: usize, to: usize, from: usize| at * from / to;
    let (red, rest) = out.split_at_mut(w * h);
    let (green, blue) = rest.split_at_mut(w * h);
    // Whole rows are added up first, which the compiler turns into wide instructions.
    let mut sums = vec![0u32; from_w * 4];
    for y in 0..h {
        let top = edge(y, h, from_h);
        let bottom = edge(y + 1, h, from_h).max(top + 1);
        sums.fill(0);
        for row in picture.rgba[top * from_w * 4..bottom * from_w * 4].chunks_exact(from_w * 4) {
            for (sum, &value) in sums.iter_mut().zip(row) {
                *sum += u32::from(value);
            }
        }
        for x in 0..w {
            let left = edge(x, w, from_w);
            let right = edge(x + 1, w, from_w).max(left + 1);
            let mut total = [0u32; 3];
            for pixel in sums[left * 4..right * 4].as_chunks::<4>().0 {
                for (total, sum) in total.iter_mut().zip(pixel) {
                    *total += sum;
                }
            }
            let share = 1.0 / (255.0 * ((right - left) * (bottom - top)) as f32);
            let at = y * w + x;
            red[at] = total[0] as f32 * share;
            green[at] = total[1] as f32 * share;
            blue[at] = total[2] as f32 * share;
        }
    }
}

/// `picture` with its alpha multiplied by `mask`, a smaller picture of `size`, scaled up smoothly.
fn masked(picture: &Picture, mask: &[f32], size: (u32, u32)) -> Arc<[u8]> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let (w, h) = (size.0 as usize, size.1 as usize);
    // The two pixels of the mask a pixel lies between, and how near it is to the second.
    let between = |at: usize, from: usize, to: usize| {
        let at = ((at as f32 + 0.5) * to as f32 / from as f32 - 0.5).clamp(0.0, (to - 1) as f32);
        (at as usize, (at as usize + 1).min(to - 1), at.fract())
    };
    let columns: Vec<_> = (0..width).map(|x| between(x, width, w)).collect();
    let mut rgba: Arc<[u8]> = Arc::clone(&picture.rgba);
    let pixels = Arc::make_mut(&mut rgba);
    let mut line = vec![0.0f32; w];
    for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate() {
        let (above, below, near) = between(y, height, h);
        let (above, below) = (&mask[above * w..][..w], &mask[below * w..][..w]);
        for ((line, a), b) in line.iter_mut().zip(above).zip(below) {
            *line = a + (b - a) * near;
        }
        for (pixel, &(left, right, near)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            let person = line[left] + (line[right] - line[left]) * near;
            pixel[3] = (f32::from(pixel[3]) * person + 0.5) as u8;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let pixel = &pixel;
        Picture {
            index: 7,
            width,
            height,
            rgba: (0..height)
                .flat_map(|y| (0..width).flat_map(move |x| pixel(x, y)))
                .collect(),
        }
    }

    #[test]
    fn the_model_sees_the_shape_of_the_picture() {
        assert_eq!(seen(1920, 1080), (512, 288));
        assert_eq!(seen(3840, 2160), (512, 288));
        assert_eq!(seen(1080, 1920), (288, 512));
        assert_eq!(seen(640, 480), (448, 336));
        assert_eq!(seen(1, 5000), (192, 768));
    }

    #[test]
    fn shrinking_averages_and_keeps_the_colours_apart() {
        let halves = picture(4, 2, |x, _| {
            if x < 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        let mut out = vec![0.0; 2 * 3];
        shrink(&halves, (2, 1), &mut out);
        assert_eq!(out, [1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        shrink(&halves, (1, 1), &mut out[..3]);
        assert_eq!(out[..3], [0.5, 0.0, 0.5]);
        // A picture smaller than what the model sees is stretched.
        let dot = picture(1, 1, |_, _| [0, 255, 0, 255]);
        shrink(&dot, (2, 1), &mut out);
        assert_eq!(out, [0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn the_mask_is_the_alpha_and_leaves_the_colours() {
        let grey = picture(4, 2, |x, _| [9, 8, 7, if x == 3 { 100 } else { 255 }]);
        let done = masked(&grey, &[0.0, 1.0], (2, 1));
        let alphas: Vec<u8> = done.chunks(4).take(4).map(|p| p[3]).collect();
        assert_eq!(alphas, [0, 64, 191, 100]);
        assert!(done.chunks(4).all(|p| p[..3] == [9, 8, 7]));
    }

    #[test]
    fn without_its_libraries_it_says_so_and_shows_nothing() {
        if std::env::var_os("XHAPE_CUTOUT_DIR").is_some() {
            return;
        }
        let cutout = Cutout::start();
        cutout.offer(1, || picture(32, 32, |_, _| [0; 4]));
        let tried = (0..500).any(|_| {
            thread::sleep(std::time::Duration::from_millis(10));
            failure().is_some()
        });
        assert!(tried && cutout.latest().is_none());
    }

    /// Needs the libraries and a graphics card, or a software one:
    /// `XHAPE_CUTOUT_DIR=… ORT_DISABLE_TELEMETRY=1 ORT_WEBGPU_EP_ALLOW_SOFTWARE_ADAPTER=1 PERSON=photo.rgb cargo
    /// test -p xhape-cutout --release -- --ignored`, where the photo is 960x540 RGB with somebody in the middle.
    /// On Windows, with the DLLs of `scripts/fetch-dxc.ps1` beside the test program, whose path cargo prints.
    /// With Mesa's llvmpipe, `LD_PRELOAD` libm and libgcc_s, whose functions its shaders look for.
    #[test]
    #[ignore = "needs the cut-out libraries and a graphics card"]
    fn somebody_is_cut_out() {
        let photo = std::fs::read(std::env::var_os("PERSON").expect("PERSON")).unwrap();
        let whole = picture(960, 540, |x, y| {
            let at = (y * 960 + x) as usize * 3;
            [photo[at], photo[at + 1], photo[at + 2], 255]
        });
        let mut model = None;
        for picture in [
            whole.clone(),
            whole.clone(),
            // Upright, as a phone sends it.
            picture(540, 540, |x, y| {
                let at = (y * 960 + x + 210) as usize * 3;
                [photo[at], photo[at + 1], photo[at + 2], 255]
            }),
        ] {
            let done = cut(&mut model, &picture).unwrap();
            let alpha = |x: u32, y: u32| done.rgba[((y * done.width + x) * 4 + 3) as usize];
            assert!(alpha(10, 10) < 10 && alpha(done.width - 10, 10) < 10);
            let kept = done.rgba.chunks(4).filter(|p| p[3] > 200).count();
            let share = kept as f64 / (done.width * done.height) as f64;
            assert!((0.03..0.6).contains(&share), "{share}");
            if let Some(dir) = std::env::var_os("OUT") {
                let name = format!("{}x{}.rgba", done.width, done.height);
                std::fs::write(std::path::Path::new(&dir).join(name), &done.rgba).unwrap();
            }
        }
        for _ in 0..3 {
            let from = std::time::Instant::now();
            let mut out = vec![0.0; 512 * 288 * 3];
            let hd = picture(1920, 1080, |x, _| [x as u8, 0, 0, 255]);
            let made = from.elapsed();
            shrink(&hd, (512, 288), &mut out);
            let shrunk = from.elapsed();
            let _ = masked(&hd, &out[..512 * 288], (512, 288));
            println!(
                "shrink {:?}, mask {:?}",
                shrunk - made,
                from.elapsed() - shrunk
            );
        }
    }

    /// As [`somebody_is_cut_out`]. Two inputs, or a monitor beside the output, share the graphics card.
    #[test]
    #[ignore = "needs the cut-out libraries and a graphics card"]
    fn two_are_cut_out_at_once() {
        let photo = std::fs::read(std::env::var_os("PERSON").expect("PERSON")).unwrap();
        let photo = &photo;
        // The middle of the photo, or a corner of it with nobody.
        let part = |left: u32| {
            picture(320, 540, move |x, y| {
                let at = (y * 960 + x + left) as usize * 3;
                [photo[at], photo[at + 1], photo[at + 2], 255]
            })
        };
        let kept = |left: u32| {
            let (picture, mut model) = (part(left), None);
            for _ in 0..4 {
                cut(&mut model, &picture).unwrap();
            }
            let done = cut(&mut model, &picture).unwrap();
            done.rgba.chunks(4).filter(|p| p[3] > 200).count()
        };
        let alone = [kept(320), kept(0)];
        assert!(alone[0] > alone[1] * 4, "{alone:?}");
        let together = thread::scope(|scope| {
            let both = [scope.spawn(|| kept(320)), scope.spawn(|| kept(0))];
            both.map(|thread| thread.join().unwrap())
        });
        assert_eq!(alone, together);
    }
}
