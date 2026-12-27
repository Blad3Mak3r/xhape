//! A MIDI port that other programs of a Windows computer see while it is open, through Windows MIDI Services.
//!
//! Windows does not bring the API of the service yet, only the service, so Xhape ships Microsoft's preview of it
//! (`scripts/fetch-midi2.ps1`). A Windows that has its own copy uses that one. It works from Windows 11 25H2; before that,
//! without the library or with the service off, opening the port says why there is none. Nothing here logs.

pub mod ump;

#[cfg(windows)]
#[allow(
    non_snake_case,
    non_upper_case_globals,
    non_camel_case_types,
    dead_code,
    clippy::all
)]
mod bindings;
#[cfg(windows)]
mod port;
#[cfg(windows)]
pub use port::Port;
