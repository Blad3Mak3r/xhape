//! Cuts the people out of a live picture with no green screen. A [`Cutout`] takes the pictures of one
//! source on a thread of its own and keeps only the newest one done, with everything that is not a
//! person transparent or out of focus (see [`Behind`]).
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

/// What a picture has behind its people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Behind {
    /// Nothing: it is transparent.
    Nothing,
    /// The rest of the picture, out of focus.
    Blur,
    StrongBlur,
}

impl Behind {
    const ALL: [Self; 3] = [Self::Nothing, Self::Blur, Self::StrongBlur];

    /// How far the blur reaches, of the height of the picture.
    fn reach(self) -> f32 {
        match self {
            Self::Nothing => 0.0,
            Self::Blur => 0.02,
            Self::StrongBlur => 0.07,
        }
    }
}

/// Makes the picture to cut, off the thread that offers it.
type Offered = Box<dyn FnOnce() -> Picture + Send>;

#[derive(Default)]
struct Slot {
    /// The newest picture offered, which replaces one not started yet.
    offered: Option<Offered>,
    /// The index of the last picture offered.
    last: Option<u64>,
    /// What was asked to be behind the people since the last picture was taken, as [`Behind::ALL`].
    asked: [bool; 3],
    /// The newest picture done with each of them.
    done: [Option<Arc<Picture>>; 3],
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

    /// Gives it the picture `index` of the source, which `picture` makes, unless it has it already,
    /// and asks for its people with `behind` behind them.
    pub fn offer(
        &self,
        index: u64,
        behind: Behind,
        picture: impl FnOnce() -> Picture + Send + 'static,
    ) {
        let mut slot = self.shared.slot();
        slot.asked[behind as usize] = true;
        if slot.last != Some(index) {
            slot.last = Some(index);
            slot.offered = Some(Box::new(picture));
            self.shared.wake.notify_one();
        }
    }

    /// The newest picture done with `behind`, `None` until the first.
    pub fn latest(&self, behind: Behind) -> Option<Arc<Picture>> {
        self.shared.slot().done[behind as usize].clone()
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
        let (offered, asked) = {
            let mut slot = shared.slot();
            loop {
                if slot.closed {
                    return;
                }
                if let Some(offered) = slot.offered.take() {
                    break (offered, std::mem::take(&mut slot.asked));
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
        match cut(&mut model, &picture, asked) {
            Ok(done) => shared.slot().done = done.map(|picture| picture.map(Arc::new)),
            Err(why) => return fail(why),
        }
    }
}

/// `picture` with only its people and each of what is `asked` behind them, by `model`, which is made
/// again when the shape changes.
fn cut(
    model: &mut Option<Model>,
    picture: &Picture,
    asked: [bool; 3],
) -> Result<[Option<Picture>; 3], String> {
    let size = seen(picture.width, picture.height);
    let model = match model {
        Some(model) if model.size == size => model,
        slot => slot.insert(Model::new(size)?),
    };
    shrink(picture, size, &mut model.picture);
    model.run()?;
    Ok(Behind::ALL.map(|behind| {
        asked[behind as usize].then(|| Picture {
            rgba: match behind {
                Behind::Nothing => masked(picture, &model.mask, size),
                _ => {
                    let back = background(&model.picture, &model.mask, size, behind.reach());
                    before(picture, &model.mask, &back, size)
                }
            },
            ..*picture
        })
    }))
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

/// What is behind the people of `small`, a picture of `size` as [`shrink`] writes it, blurred over
/// `reach` of its height: red, green and blue, 0 to 255. The people leave no trace around them.
fn background(small: &[f32], mask: &[f32], size: (u32, u32), reach: f32) -> Vec<[f32; 4]> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let (red, rest) = small.split_at(w * h);
    let (green, blue) = rest.split_at(w * h);
    // The light of each pixel times its weight, and its weight: next to nothing for a person's.
    let mut lit: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let weight = (1.0 - mask[i]).powi(4) + 0.0001;
            [red[i], green[i], blue[i], 1.0].map(|v| v * weight)
        })
        .collect();
    let radius = ((reach * h as f32).round() as usize).max(1);
    let mut other = lit.clone();
    // Three boxes are as good as a Gaussian. Each pass lies the picture on its side.
    for _ in 0..3 {
        box_blur(&lit, &mut other, w, radius);
        box_blur(&other, &mut lit, h, radius);
    }
    for pixel in &mut lit {
        *pixel = pixel.map(|v| v * 255.0 / pixel[3]);
    }
    lit
}

/// The rows of `from`, `width` wide, averaged over `radius` to each side, as the columns of `to`.
fn box_blur(from: &[[f32; 4]], to: &mut [[f32; 4]], width: usize, radius: usize) {
    let height = from.len() / width;
    let share = 1.0 / (2 * radius + 1) as f32;
    for (y, row) in from.chunks_exact(width).enumerate() {
        // The pixels at the ends go on beyond them.
        let at = |x: usize| row[x.saturating_sub(radius).min(width - 1)];
        let mut sum = [0.0f32; 4];
        for x in 0..=2 * radius {
            let pixel = at(x);
            for c in 0..4 {
                sum[c] += pixel[c];
            }
        }
        for x in 0..width {
            to[x * height + y] = sum.map(|v| v * share);
            let (first, next) = (at(x), at(x + 2 * radius + 1));
            for c in 0..4 {
                sum[c] += next[c] - first[c];
            }
        }
    }
}

/// The two pixels of a side of `to` that pixel `at` of one of `from` lies between, and how near it
/// is to the second.
fn between(at: usize, from: usize, to: usize) -> (usize, usize, f32) {
    let at = ((at as f32 + 0.5) * to as f32 / from as f32 - 0.5).clamp(0.0, (to - 1) as f32);
    (at as usize, (at as usize + 1).min(to - 1), at.fract())
}

/// The people of `picture`, by `mask`, before `back`, both smaller, of `size`, and scaled up smoothly.
fn before(picture: &Picture, mask: &[f32], back: &[[f32; 4]], size: (u32, u32)) -> Arc<[u8]> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let (w, h) = (size.0 as usize, size.1 as usize);
    let columns: Vec<_> = (0..width).map(|x| between(x, width, w)).collect();
    let mut rgba: Arc<[u8]> = Arc::clone(&picture.rgba);
    let pixels = Arc::make_mut(&mut rgba);
    // A row of the background, with the mask in the place of its weight.
    let mut line = vec![[0.0f32; 4]; w];
    for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate() {
        let (above, below, near) = between(y, height, h);
        for (x, line) in line.iter_mut().enumerate() {
            let (a, b) = (above * w + x, below * w + x);
            for c in 0..3 {
                line[c] = back[a][c] + (back[b][c] - back[a][c]) * near;
            }
            line[3] = mask[a] + (mask[b] - mask[a]) * near;
        }
        for (pixel, &(left, right, near)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            let (left, right) = (line[left], line[right]);
            let [r, g, b, person] = std::array::from_fn(|c| left[c] + (right[c] - left[c]) * near);
            let person = person * f32::from(pixel[3]) / 255.0;
            for (value, behind) in pixel.iter_mut().zip([r, g, b]) {
                *value = (behind + (f32::from(*value) - behind) * person + 0.5) as u8;
            }
            pixel[3] = 255;
        }
    }
    rgba
}

/// `picture` with its alpha multiplied by `mask`, a smaller picture of `size`, scaled up smoothly.
fn masked(picture: &Picture, mask: &[f32], size: (u32, u32)) -> Arc<[u8]> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let (w, h) = (size.0 as usize, size.1 as usize);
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
    fn the_people_leave_no_trace_in_the_blurred_background() {
        // A red person in the middle of a wall that goes from black to blue.
        let size = (64, 32);
        let person = |x: u32| (24..40).contains(&x);
        let whole = picture(64, 32, |x, _| {
            if person(x) {
                [255, 0, 0, 255]
            } else {
                [0, 0, (x * 4) as u8, 255]
            }
        });
        let mut small = vec![0.0; 64 * 32 * 3];
        shrink(&whole, size, &mut small);
        let mask: Vec<f32> = (0..64 * 32)
            .map(|i| f32::from(u8::from(person(i % 64))))
            .collect();
        let back = background(&small, &mask, size, 0.1);
        // Deep inside the person, where they cover it, it does not matter.
        let seen = (0..64 * 32).filter(|i| !person(i % 64));
        assert!(
            seen.clone().all(|i| back[i as usize][0] < 5.0),
            "no red is left"
        );
        assert!(back[10][2] < 60.0 && back[60][2] > 200.0, "{:?}", back[60]);
        let done = before(&whole, &mask, &back, size);
        let at = |x: usize| &done[(16 * 64 + x) * 4..][..4];
        assert_eq!(at(32), [255, 0, 0, 255]);
        assert!(at(60)[2] > 200 && at(60)[3] == 255);
    }

    #[test]
    fn without_its_libraries_it_says_so_and_shows_nothing() {
        if std::env::var_os("XHAPE_CUTOUT_DIR").is_some() {
            return;
        }
        let cutout = Cutout::start();
        cutout.offer(1, Behind::Nothing, || picture(32, 32, |_, _| [0; 4]));
        let tried = (0..500).any(|_| {
            thread::sleep(std::time::Duration::from_millis(10));
            failure().is_some()
        });
        assert!(tried && cutout.latest(Behind::Nothing).is_none());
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
            let [done, _, blurred] = cut(&mut model, &picture, [true, false, true]).unwrap();
            let (done, blurred) = (done.unwrap(), blurred.unwrap());
            assert!(blurred.rgba.chunks(4).all(|p| p[3] == 255));
            let alpha = |x: u32, y: u32| done.rgba[((y * done.width + x) * 4 + 3) as usize];
            assert!(alpha(10, 10) < 10 && alpha(done.width - 10, 10) < 10);
            let kept = done.rgba.chunks(4).filter(|p| p[3] > 200).count();
            let share = kept as f64 / (done.width * done.height) as f64;
            assert!((0.03..0.6).contains(&share), "{share}");
            if let Some(dir) = std::env::var_os("OUT") {
                let name = format!("{}x{}.rgba", done.width, done.height);
                let dir = std::path::Path::new(&dir);
                std::fs::write(dir.join(&name), &done.rgba).unwrap();
                std::fs::write(dir.join(format!("blurred-{name}")), &blurred.rgba).unwrap();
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
            let masked = from.elapsed();
            let back = background(&out, &out[..512 * 288], (512, 288), 0.07);
            let blurred = from.elapsed();
            let _ = before(&hd, &out[..512 * 288], &back, (512, 288));
            println!(
                "shrink {:?}, mask {:?}, blur {:?}, put before it {:?}",
                shrunk - made,
                masked - shrunk,
                blurred - masked,
                from.elapsed() - blurred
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
                cut(&mut model, &picture, [true, false, false]).unwrap();
            }
            let [done, ..] = cut(&mut model, &picture, [true, false, false]).unwrap();
            let done = done.unwrap();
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
