//! How the C allocator keeps memory, which the libraries (FFmpeg, the graphics driver) share with Rust.

/// How many heaps glibc may keep. It gives threads heaps of their own, up to eight per core, and
/// holds on to what each one frees: a long show, whose decoders and monitors come and go, ends up
/// with gigabytes that nothing uses.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const MAX_HEAPS: libc::c_int = 2;

/// Bounds the memory the allocator keeps after it is freed. Call it before there are other threads.
pub fn limit_heaps() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `mallopt` only sets a number of the allocator, and takes any.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, MAX_HEAPS);
    }
}
