//! Native Wayland drops for both editors. Winit reads the shared socket. Our queue
//! dispatches only its own pending events, and the UI never waits for a file manager.
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use slint::winit_030::winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use slint::winit_030::winit::window::Window;
use wayland_client::backend::Backend;
use wayland_client::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_registry::{self, WlRegistry},
    wl_seat::WlSeat,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};

use slint::{ComponentHandle, winit_030::WinitWindowAccessor};

// Freeze the destination on release, before the asynchronous URI transfer.
pub(crate) type Import = Box<dyn FnOnce(Vec<PathBuf>)>;

pub(crate) trait Target {
    fn accepts(&self, position: Position) -> bool;
    fn prepare(self: Rc<Self>, position: Position) -> Option<Import>;
}

pub(crate) fn attach<E: Target + 'static, W: ComponentHandle + 'static>(
    editor: &Rc<E>,
    window: &W,
    install: fn(&E, Receiver),
) {
    let weak = Rc::downgrade(editor);
    let window = window.as_weak();
    if let Err(err) = slint::spawn_local(async move {
        let Some(window) = window.upgrade() else {
            return;
        };
        if let Ok(native) = window.window().winit_window().await
            && let Some(editor) = weak.upgrade()
            && let Some(receiver) = Receiver::new(native, weak)
        {
            install(&editor, receiver);
        }
    }) {
        log::warn!("could not attach Wayland file drops: {err}");
    }
}

const MIME: &str = "text/uri-list";
type Position = (f32, f32);

pub(super) struct Receiver {
    state: State,
    queue: EventQueue<State>,
    // Drop the guest backend before the owner of the borrowed display.
    _window: Arc<Window>,
}

struct State {
    editor: Weak<dyn Target>,
    surface: usize,
    manager: Option<WlDataDeviceManager>,
    seats: Vec<Seat>,
    drag: Option<Drag>,
    transfers: Vec<Transfer>,
}

struct Seat {
    name: u32,
    seat: WlSeat,
    device: Option<WlDataDevice>,
}

impl Drop for Seat {
    fn drop(&mut self) {
        if let Some(device) = self.device.take() {
            device.release();
        }
        if self.seat.version() >= 5 {
            self.seat.release();
        }
    }
}

impl Receiver {
    fn new(window: Arc<Window>, editor: Weak<dyn Target>) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: the raw display comes from winit's live Wayland window. The Arc below
        // keeps it alive until the queue and all its proxies have been dropped.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        Some(Self {
            state: State {
                editor,
                surface: handle.surface.as_ptr() as usize,
                manager: None,
                seats: Vec::new(),
                drag: None,
                transfers: Vec::new(),
            },
            queue,
            _window: window,
        })
    }

    pub(super) fn poll(&mut self) -> (Option<Position>, Vec<(Import, Vec<PathBuf>)>) {
        if let Err(err) = self.queue.dispatch_pending(&mut self.state) {
            log::warn!("Wayland drag event: {err}");
            self.state.drag = None;
        }
        // Autoscroll can move a cell under a stationary pointer.
        if let Some(drag) = &mut self.state.drag
            && let Some(editor) = self.state.editor.upgrade()
        {
            drag.update(editor.as_ref());
        }
        let mut ready = Vec::new();
        self.state.transfers.retain_mut(|transfer| {
            match transfer.read() {
                Ok(None) => return true,
                Ok(Some(paths)) => {
                    if let Some(pending) = transfer.pending.take() {
                        ready.push((pending, paths));
                    }
                    if transfer
                        .drag
                        .offer
                        .data::<Types>()
                        .is_some_and(|t| t.copy.load(Ordering::Relaxed))
                    {
                        transfer.drag.offer.finish();
                    }
                }
                Err(err) => log::warn!("Wayland file list: {err}"),
            }
            false
        });
        // Winit also flushes the display when the loop goes idle.
        let _ = self.queue.flush();
        (self.state.drag.as_ref().map(|drag| drag.position), ready)
    }
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore WlDataDeviceManager);

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_data_device_manager" if version >= 3 => {
                    state.manager = Some(registry.bind(name, 3, qh, ()));
                }
                "wl_seat" => state.seats.push(Seat {
                    name,
                    seat: registry.bind(name, version.min(5), qh, ()),
                    device: None,
                }),
                _ => return,
            },
            wl_registry::Event::GlobalRemove { name } => {
                state.seats.retain(|seat| seat.name != name);
                if state.drag.as_ref().is_some_and(|drag| drag.seat == name) {
                    state.drag = None;
                }
            }
            _ => return,
        }
        if let Some(manager) = &state.manager {
            for seat in &mut state.seats {
                if seat.device.is_none() {
                    seat.device = Some(manager.get_data_device(&seat.seat, qh, seat.name));
                }
            }
        }
    }
}

#[derive(Default)]
struct Types {
    uris: AtomicBool,
    copy: AtomicBool,
}

impl Dispatch<WlDataOffer, Types> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        types: &Types,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == MIME => {
                types.uris.store(true, Ordering::Relaxed)
            }
            wl_data_offer::Event::Action { dnd_action } => types.copy.store(
                dnd_action == WEnum::Value(DndAction::Copy),
                Ordering::Relaxed,
            ),
            _ => {}
        }
    }
}

struct Drag {
    seat: u32,
    serial: u32,
    offer: WlDataOffer,
    position: Position,
    accepted: Option<bool>,
}

impl Drag {
    fn update(&mut self, editor: &dyn Target) {
        let valid = editor.accepts(self.position);
        if self.accepted != Some(valid) {
            self.offer
                .accept(self.serial, valid.then(|| MIME.to_owned()));
            self.accepted = Some(valid);
        }
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        self.offer.destroy();
    }
}

impl Dispatch<WlDataDevice, u32> for State {
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Types::default())
    ]);

    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        seat: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event;
        let Some(editor) = state.editor.upgrade() else {
            return;
        };
        match event {
            // Clipboard offers belong to the toolkit. Never request their contents.
            Event::Selection { id: Some(offer) } => offer.destroy(),
            Event::Enter {
                serial,
                surface,
                x,
                y,
                id: Some(offer),
            } => {
                if surface.id().as_ptr() as usize != state.surface
                    || !offer
                        .data::<Types>()
                        .is_some_and(|t| t.uris.load(Ordering::Relaxed))
                {
                    offer.destroy();
                    return;
                }
                offer.set_actions(DndAction::Copy, DndAction::Copy);
                state.drag = Some(Drag {
                    seat: *seat,
                    serial,
                    offer,
                    position: (x as f32, y as f32),
                    accepted: None,
                });
            }
            Event::Motion { x, y, .. } => {
                if let Some(drag) = state.drag.as_mut().filter(|drag| drag.seat == *seat) {
                    drag.position = (x as f32, y as f32);
                }
            }
            Event::Leave | Event::Drop
                if state.drag.as_ref().is_some_and(|drag| drag.seat == *seat) =>
            {
                let Some(drag) = state.drag.take() else {
                    return;
                };
                if matches!(event, Event::Drop)
                    && drag.accepted == Some(true)
                    && let Some(pending) = editor.prepare(drag.position)
                {
                    match Transfer::start(drag, pending) {
                        Ok(transfer) => state.transfers.push(transfer),
                        Err(err) => log::warn!("Wayland file drop: {err}"),
                    }
                }
            }
            _ => {}
        }
    }
}

struct Transfer {
    drag: Drag,
    pending: Option<Import>,
    stream: UnixStream,
    started: Instant,
    bytes: Vec<u8>,
}

impl Transfer {
    fn start(drag: Drag, pending: Import) -> io::Result<Self> {
        let (stream, writer) = UnixStream::pair()?;
        stream.set_nonblocking(true)?;
        drag.offer.receive(MIME.to_owned(), writer.as_fd());
        Ok(Self {
            drag,
            pending: Some(pending),
            stream,
            started: Instant::now(),
            bytes: Vec::new(),
        })
    }

    fn read(&mut self) -> io::Result<Option<Vec<PathBuf>>> {
        if self.started.elapsed() > Duration::from_secs(10) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        read_list(&mut self.stream, &mut self.bytes)
    }
}

// Bound both the memory for an untrusted offer and the work per frame.
const MAX_BYTES: usize = 1024 * 1024;

fn read_list(stream: &mut UnixStream, bytes: &mut Vec<u8>) -> io::Result<Option<Vec<PathBuf>>> {
    let mut chunk = [0; 16 * 1024];
    match stream.read(&mut chunk) {
        Ok(0) => return Ok(Some(paths(bytes))),
        Ok(n) if bytes.len() + n <= MAX_BYTES => bytes.extend_from_slice(&chunk[..n]),
        Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
        Err(err) => return Err(err),
    }
    Ok(None)
}

fn paths(bytes: &[u8]) -> Vec<PathBuf> {
    bytes
        .split(|b| *b == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .map(str::trim)
        .filter(|line| {
            line.get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("file:/"))
        })
        .filter_map(|line| url::Url::parse(line).ok())
        .filter(|uri| uri.host_str().is_none())
        .filter_map(|uri| uri.to_file_path().ok())
        .filter(|path| !path.as_os_str().as_encoded_bytes().contains(&0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_local_file_uris_are_decoded_in_order() {
        let list = b"# comment\r\nfile:///show/one%20two.mp4\r\nhttps://example.org/a.png\n\
                     file://server/share/movie.mov\nfile:relative.mov\nfile:///bad%00.png\n\
                     file://localhost/show/azul%23%C3%B1.png\n";
        assert_eq!(
            paths(list),
            [
                PathBuf::from("/show/one two.mp4"),
                PathBuf::from("/show/azul#ñ.png")
            ]
        );
    }

    #[test]
    fn fragmented_drop_is_one_batch_only_at_eof() {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut bytes = vec![];
        assert!(read_list(&mut reader, &mut bytes).unwrap().is_none());
        for part in ["file:///one.mp4\r\nfile:///t%", "20wo.png"] {
            writer.write_all(part.as_bytes()).unwrap();
            assert!(read_list(&mut reader, &mut bytes).unwrap().is_none());
        }
        drop(writer);
        assert_eq!(
            read_list(&mut reader, &mut bytes).unwrap().unwrap(),
            [PathBuf::from("/one.mp4"), PathBuf::from("/t wo.png")]
        );
    }

    #[test]
    fn oversized_drop_never_imports_a_partial_list() {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(b"x").unwrap();
        let mut bytes = vec![0; MAX_BYTES];
        assert_eq!(
            read_list(&mut reader, &mut bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
