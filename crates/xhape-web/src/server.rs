//! The server: the pages, the sign-in and one WebSocket for each page that is open.
//!
//! It runs on a thread of its own (`xhape-web`) with a small asynchronous runtime, which ends when the [`Server`] is
//! dropped. A page hears who it is (`you`) and, if it may follow the show, the parts of the [`Scene`] that changed. A
//! slow page skips states instead of queueing them. Every message it sends is checked against its role as it is now.
//!
//! The same port speaks HTTP and HTTPS: what a browser says first tells which. The page of the camera needs the second,
//! and is signed in by the cookie of the others, which a browser gives to every port and scheme of an address.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Path, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, ORIGIN, REFERRER_POLICY,
    SET_COOKIE, USER_AGENT, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::time::{MissedTickBehavior, interval, timeout};
use tokio_rustls::TlsAcceptor;

use crate::devices::{self, Access, Devices, Peer, Refused};
use crate::{
    Action, CameraOffer, CameraRefused, Certificates, Mode, Role, Scene, Show, client, neighbours,
};

/// How often the show is looked at.
const SCENE_EVERY: Duration = Duration::from_millis(100);
/// How often a page is asked whether it is still there, and how long it may say nothing: a phone that left the network
/// must let go of the clips it holds.
const PING_EVERY: Duration = Duration::from_secs(2);
const SILENT_FOR: Duration = Duration::from_secs(6);
/// How long a message or a request may take to pass.
const STALLED: Duration = Duration::from_secs(5);
/// Pages open at once.
const MAX_PAGES: usize = 32;
/// Connections open at once, in all and from one address (a browser opens up to six).
const MAX_CONNECTIONS: usize = 128;
const MAX_PER_ADDRESS: usize = 16;
/// The longest message a page sends, and how many in a second.
const MAX_MESSAGE: usize = 1024;
const MAX_RATE: u32 = 400;
/// The longest offer of a camera: a browser lists every codec it knows.
const MAX_OFFER: usize = 64 * 1024;
/// The first byte of a browser that wants HTTPS.
const TLS_HANDSHAKE: u8 = 0x16;
/// Pictures of clips made at once: the show needs the processor more.
const MAX_PICTURES: usize = 2;

const COOKIE_NAME: &str = "xhape";
/// Browsers keep no cookie for longer. It is given again on every visit.
const COOKIE_AGE: u32 = 400 * 24 * 60 * 60;

/// The files of the pages: path, type and contents.
const FILES: [(&str, &str, &[u8]); 20] = [
    (
        "/",
        "text/html; charset=utf-8",
        include_bytes!("../pages/index.html"),
    ),
    (
        "/install",
        "text/html; charset=utf-8",
        include_bytes!("../pages/install.html"),
    ),
    (
        "/camera",
        "text/html; charset=utf-8",
        include_bytes!("../pages/camera.html"),
    ),
    (
        "/style.css",
        "text/css; charset=utf-8",
        include_bytes!("../pages/style.css"),
    ),
    (
        "/app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/app.js"),
    ),
    (
        "/cue.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/cue.js"),
    ),
    (
        "/vj.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/vj.js"),
    ),
    (
        "/camera.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/camera.js"),
    ),
    (
        "/lens.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/lens.js"),
    ),
    (
        "/ping.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/ping.js"),
    ),
    (
        "/install.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/install.js"),
    ),
    (
        "/offline.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/offline.js"),
    ),
    (
        "/dom.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/dom.js"),
    ),
    (
        "/words.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../pages/words.js"),
    ),
    (
        "/manifest.webmanifest",
        "application/manifest+json",
        include_bytes!("../pages/manifest.webmanifest"),
    ),
    (
        "/icon.svg",
        "image/svg+xml",
        include_bytes!("../pages/icon.svg"),
    ),
    (
        "/icon-192.png",
        "image/png",
        include_bytes!("../pages/icon-192.png"),
    ),
    (
        "/icon-512.png",
        "image/png",
        include_bytes!("../pages/icon-512.png"),
    ),
    (
        "/icon-maskable.png",
        "image/png",
        include_bytes!("../pages/icon-maskable.png"),
    ),
    (
        "/icon-apple.png",
        "image/png",
        include_bytes!("../pages/icon-apple.png"),
    ),
];

/// Keeps the pages in the device, so that they open without Xhape. The browser only runs it over HTTPS, with a
/// certificate the device trusts. The list of files and their mark go before it, so a new version of a page is a new
/// version of this too.
const WORKER: &str = include_str!("../pages/worker.js");

struct Shared {
    show: Arc<dyn Show>,
    devices: Arc<Devices>,
    certificates: Arc<Certificates>,
    /// None until the show was looked at for the first time.
    scene: watch::Sender<Option<Arc<Scene>>>,
    pages: AtomicUsize,
    pictures: Semaphore,
}

/// The server while it listens. Dropping it closes every connection.
pub struct Server {
    address: SocketAddrV4,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on `address`; with port 0 the system chooses one.
    pub fn start(
        address: SocketAddrV4,
        devices: Arc<Devices>,
        certificates: Arc<Certificates>,
        show: Arc<dyn Show>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .thread_name("xhape-web-show")
            .build()?;
        let (stop, stopped) = oneshot::channel();
        let shared = Arc::new(Shared {
            show,
            devices,
            certificates,
            scene: watch::Sender::new(None),
            pages: AtomicUsize::new(0),
            pictures: Semaphore::new(MAX_PICTURES),
        });
        let thread = std::thread::Builder::new()
            .name("xhape-web".into())
            .spawn(move || {
                runtime.block_on(async {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    tokio::select! {
                        () = accept(listener, Arc::clone(&shared)) => {}
                        () = look(Arc::clone(&shared)) => {}
                        () = tell_changes(shared) => {}
                        _ = stopped => {}
                    }
                });
                // A look at the show that is on its way must not hold the one who closes the server.
                runtime.shutdown_background();
            })?;
        Ok(Self {
            address: SocketAddrV4::new(*address.ip(), port),
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn address(&self) -> SocketAddrV4 {
        self.address
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Keeps the scene fresh while a page is open.
async fn look(shared: Arc<Shared>) {
    let mut every = interval(SCENE_EVERY);
    every.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if shared.scene.receiver_count() == 0 {
            continue;
        }
        let show = Arc::clone(&shared.show);
        if let Ok(scene) = tokio::task::spawn_blocking(move || show.scene()).await {
            shared.scene.send_if_modified(|last| {
                let new = last.as_deref() != Some(&scene);
                if new {
                    *last = Some(Arc::new(scene));
                }
                new
            });
        }
    }
}

/// Tells the application of the changes of the devices.
async fn tell_changes(shared: Arc<Shared>) {
    let mut changes = shared.devices.changes();
    while changes.changed().await.is_ok() {
        let show = Arc::clone(&shared.show);
        let _ = tokio::task::spawn_blocking(move || show.devices_changed()).await;
    }
}

/// The connections open from each address.
type PerAddress = Arc<Mutex<HashMap<IpAddr, usize>>>;

struct Connection {
    open: PerAddress,
    ip: IpAddr,
}

impl Connection {
    /// `None` when there are too many.
    fn open(open: &PerAddress, ip: IpAddr) -> Option<Self> {
        let mut counts = open.lock().unwrap_or_else(PoisonError::into_inner);
        if counts.values().sum::<usize>() >= MAX_CONNECTIONS {
            return None;
        }
        let count = counts.entry(ip).or_default();
        if *count >= MAX_PER_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Self {
            open: Arc::clone(open),
            ip,
        })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut counts = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

/// How a browser reached this computer.
#[derive(Clone, Copy)]
struct Reached {
    /// The address of this computer it used.
    local: Ipv4Addr,
    scheme: &'static str,
}

async fn accept(listener: tokio::net::TcpListener, shared: Arc<Shared>) {
    let router = router(Arc::clone(&shared));
    let open = PerAddress::default();
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            // Out of handles, most likely: leave some time for connections to close.
            tokio::time::sleep(SCENE_EVERY).await;
            continue;
        };
        let Some(connection) = Connection::open(&open, peer.ip()) else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let router = router.clone().layer(Extension(peer));
        let shared = Arc::clone(&shared);
        tokio::spawn(async move {
            let _connection = connection;
            welcome(stream, router, shared).await;
        });
    }
}

/// Finds out whether a browser wants HTTP or HTTPS, and serves it.
async fn welcome(stream: TcpStream, router: Router, shared: Arc<Shared>) {
    let Ok(SocketAddr::V4(local)) = stream.local_addr() else {
        return;
    };
    let mut reached = Reached {
        local: *local.ip(),
        scheme: "http",
    };
    let mut first = [0];
    if !matches!(timeout(STALLED, stream.peek(&mut first)).await, Ok(Ok(1))) {
        return;
    }
    if first[0] != TLS_HANDSHAKE {
        return serve_http(stream, router.layer(Extension(reached))).await;
    }
    reached.scheme = "https";
    // Making the certificate of a new address and keeping it takes a moment.
    let made = move || shared.certificates.config(reached.local);
    let Ok(Ok(config)) = tokio::task::spawn_blocking(made).await else {
        return;
    };
    if let Ok(Ok(stream)) = timeout(STALLED, TlsAcceptor::from(config).accept(stream)).await {
        serve_http(stream, router.layer(Extension(reached))).await;
    }
}

async fn serve_http(stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, router: Router) {
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(STALLED)
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router))
        .with_upgrades()
        .await;
}

fn router(shared: Arc<Shared>) -> Router {
    let mut router = Router::new()
        .route("/sign-in", post(sign_in))
        .route("/ws", get(open_page))
        .route("/picture/{clip}", get(picture))
        .route("/certificate.crt", get(certificate))
        .route("/name", get(name))
        .route(
            "/camera",
            post(camera).layer(DefaultBodyLimit::max(MAX_OFFER)),
        );
    let worker = worker();
    router = router.route(
        "/worker.js",
        get(move |headers: HeaderMap| async move {
            file(&headers, "text/javascript; charset=utf-8", worker)
        }),
    );
    for (path, kind, contents) in FILES {
        router = router.route(
            path,
            get(move |headers: HeaderMap| async move { file(&headers, kind, contents) }),
        );
    }
    router
        .layer(DefaultBodyLimit::max(MAX_MESSAGE))
        .layer(middleware::from_fn_with_state(Arc::clone(&shared), guard))
        .with_state(shared)
}

/// [`WORKER`] with the files it keeps and a mark that changes with any of them.
fn worker() -> String {
    let mut mark = Sha256::new();
    mark.update(WORKER);
    for (_, _, contents) in FILES {
        mark.update(contents);
    }
    let mark = devices::hex(&mark.finalize()[..8]);
    let files = FILES.map(|(path, ..)| path);
    format!("const VERSION = {mark:?};\nconst FILES = {files:?};\n{WORKER}")
}

/// Turns away what another site asks for through the browser of a device that is in. The pages are opened by address or
/// by the name of this computer, so any other name in `Host` is one that somebody pointed here; and what changes
/// something says from which page it comes.
async fn guard(State(shared): State<Arc<Shared>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = text(headers, HOST);
    let named = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if named != "localhost"
        && named.parse::<Ipv4Addr>().is_err()
        && named != shared.certificates.host()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let origin = text(headers, ORIGIN);
    let scheme = request
        .extensions()
        .get::<Reached>()
        .map_or("", |reached| reached.scheme);
    let ours = origin
        .strip_prefix(scheme)
        .and_then(|rest| rest.strip_prefix("://"))
        == Some(host);
    let must_say = request.method() != Method::GET || request.uri().path() == "/ws";
    if !ours && (must_say || !origin.is_empty()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

fn text(headers: &HeaderMap, name: axum::http::HeaderName) -> &str {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

fn file(headers: &HeaderMap, kind: &'static str, contents: impl IntoResponse) -> Response {
    let mut response = (
        [
            (CONTENT_TYPE, kind),
            (CACHE_CONTROL, "no-cache"),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (REFERRER_POLICY, "no-referrer"),
            (
                CONTENT_SECURITY_POLICY,
                "default-src 'self'; connect-src 'self' ws: wss: https:; style-src 'self' 'unsafe-inline'; \
                 frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
            ),
        ],
        contents,
    )
        .into_response();
    if let Some(cookie) = token(headers).and_then(cookie) {
        response.headers_mut().insert(SET_COOKIE, cookie);
    }
    response
}

/// The token of the cookie, as far as it looks like one.
fn token(headers: &HeaderMap) -> Option<&str> {
    text(headers, COOKIE)
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, token)| token)
        .filter(|token| token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn cookie(token: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={token}; Path=/; Max-Age={COOKIE_AGE}; HttpOnly; SameSite=Strict"
    ))
    .ok()
}

/// Who is at the other end. Only IPv4 is listened to.
fn peer(address: SocketAddr) -> Peer {
    let ip = match address.ip() {
        IpAddr::V4(ip) => ip,
        IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
    };
    Peer {
        ip,
        mac: neighbours::mac_of(ip),
    }
}

#[derive(Deserialize)]
struct SignIn {
    name: String,
    /// How many fingers the screen takes.
    #[serde(default)]
    touches: u32,
}

async fn sign_in(
    State(shared): State<Arc<Shared>>,
    Extension(address): Extension<SocketAddr>,
    headers: HeaderMap,
    Json(asked): Json<SignIn>,
) -> Response {
    let device = client::detect(text(&headers, USER_AGENT), asked.touches);
    let answer = shared.devices.sign_in(&asked.name, device, peer(address));
    match answer {
        Ok(token) => {
            let mut response = StatusCode::NO_CONTENT.into_response();
            if let Some(cookie) = cookie(&token) {
                response.headers_mut().insert(SET_COOKIE, cookie);
            }
            response
        }
        Err(refused) => {
            let status = match refused {
                Refused::Name => StatusCode::BAD_REQUEST,
                Refused::Banned => StatusCode::FORBIDDEN,
                Refused::Full => StatusCode::TOO_MANY_REQUESTS,
            };
            (status, Json(refused)).into_response()
        }
    }
}

/// The still picture of a clip, for a device that may see the grid. The page asks with a mark that changes with the
/// picture, so its browser can keep it for good.
async fn picture(
    State(shared): State<Arc<Shared>>,
    Path(clip): Path<String>,
    headers: HeaderMap,
) -> Response {
    let role = token(&headers)
        .and_then(|token| shared.devices.approved(token))
        .map_or(Role::None, |device| device.role(Mode::Vj));
    if role < Role::Viewer {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(_turn) = shared.pictures.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let show = Arc::clone(&shared.show);
    let made = tokio::task::spawn_blocking(move || show.picture(&clip)).await;
    match made {
        Ok(Some(jpeg)) => (
            [
                (CONTENT_TYPE, "image/jpeg"),
                (CACHE_CONTROL, "private, max-age=31536000, immutable"),
                (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            jpeg,
        )
            .into_response(),
        _ => (StatusCode::NOT_FOUND, [(CACHE_CONTROL, "no-store")]).into_response(),
    }
}

/// The authority of this computer, for a device to trust it.
async fn certificate(State(shared): State<Arc<Shared>>) -> Response {
    match shared.certificates.authority() {
        Some(certificate) => (
            [
                (CONTENT_TYPE, "application/x-x509-ca-cert"),
                (CACHE_CONTROL, "no-store"),
                (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            certificate,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The name of this computer. A page that reaches it over HTTPS knows that the device trusts the authority.
async fn name(State(shared): State<Arc<Shared>>) -> impl IntoResponse {
    ([(CACHE_CONTROL, "no-store")], shared.certificates.host())
}

/// A device whose camera is in. It counts as a page that is open.
struct Filming {
    shared: Weak<Shared>,
    devices: Arc<Devices>,
    id: String,
}

impl Filming {
    /// Whether the server still runs and the operator lets the device go on.
    fn may(&self) -> bool {
        self.shared.strong_count() > 0
            && self.devices.get(&self.id).is_some_and(|device| {
                device.access == Access::Approved && device.role(Mode::Vj) >= Role::Camera
            })
    }
}

impl Drop for Filming {
    fn drop(&mut self) {
        self.devices.leave(&self.id);
    }
}

/// Takes the camera of a device: the offer of its browser comes in and the answer goes out. The video itself takes a
/// way of its own.
async fn camera(
    State(shared): State<Arc<Shared>>,
    Extension(address): Extension<SocketAddr>,
    Extension(reached): Extension<Reached>,
    headers: HeaderMap,
    offer: String,
) -> Response {
    let refuse = |why| (StatusCode::FORBIDDEN, Json(why)).into_response();
    let Some(id) = token(&headers).and_then(|token| shared.devices.arrive(token, peer(address)))
    else {
        return refuse(CameraRefused::Access);
    };
    let filming = Filming {
        shared: Arc::downgrade(&shared),
        devices: Arc::clone(&shared.devices),
        id,
    };
    let device = shared.devices.get(&filming.id).filter(|_| filming.may());
    let Some(device) = device else {
        return refuse(CameraRefused::Access);
    };
    let camera = CameraOffer {
        device: device.id,
        name: device.name,
        local: reached.local,
        offer,
        may_go_on: Box::new(move || filming.may()),
    };
    let show = Arc::clone(&shared.show);
    match tokio::task::spawn_blocking(move || show.camera(camera)).await {
        Ok(Ok(answer)) => ([(CONTENT_TYPE, "application/sdp")], answer).into_response(),
        Ok(Err(why)) => refuse(why),
        Err(_) => refuse(CameraRefused::Failed),
    }
}

async fn open_page(
    State(shared): State<Arc<Shared>>,
    Extension(address): Extension<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(place) = Place::take(&shared) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let device = token(&headers).and_then(|token| shared.devices.arrive(token, peer(address)));
    let visit = device.map(|id| Visit {
        id,
        place,
        held: Vec::new(),
        nudges: false,
    });
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| async move {
            match visit {
                Some(visit) => serve(socket, visit).await,
                None => stranger(socket).await,
            }
        })
}

/// One of the pages that may be open, given back when it closes.
struct Place(Arc<Shared>);

impl Place {
    fn take(shared: &Arc<Shared>) -> Option<Self> {
        let place = Self(Arc::clone(shared));
        (shared.pages.fetch_add(1, Ordering::Relaxed) < MAX_PAGES).then_some(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.pages.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A device with a page open. However the page closes, the clips and the nudge it held are let go.
struct Visit {
    id: String,
    place: Place,
    held: Vec<String>,
    nudges: bool,
}

impl Visit {
    /// Lets go of what `role` may not hold.
    fn let_go(&mut self, role: Role) {
        if role < Role::Launcher {
            for clip in self.held.drain(..) {
                self.place.0.show.act(Action::Release { clip });
            }
        }
        if role < Role::Operator && std::mem::take(&mut self.nudges) {
            self.place.0.show.act(Action::Nudge { direction: 0 });
        }
    }

    /// Does what a page asks for, if `role` may.
    fn ask(&mut self, action: Action, role: Role) {
        if !action.is_valid() {
            return;
        }
        // A finger that goes up is heard whatever the role is by now, and only for what it went down on.
        if let Action::Release { clip } = &action {
            let Some(at) = self.held.iter().position(|held| held == clip) else {
                return;
            };
            self.held.swap_remove(at);
        } else if action == (Action::Nudge { direction: 0 }) {
            if !std::mem::take(&mut self.nudges) {
                return;
            }
        } else if role < action.needs().1 {
            return;
        }
        if let Action::Press { clip } = &action {
            if self.held.len() >= 16 {
                return;
            }
            self.held.push(clip.clone());
        }
        if let Action::Nudge { direction: 1 | -1 } = action {
            self.nudges = true;
        }
        self.place.0.show.act(action);
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        self.let_go(Role::None);
        self.place.0.devices.leave(&self.id);
    }
}

/// What a page is told of itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct You {
    /// None for a device that has not signed in.
    access: Option<Access>,
    name: String,
    /// The digits to compare with those Xhape shows, while it waits.
    code: String,
    mode: Option<Mode>,
    role: Role,
    /// The version of Xhape, once the device is in.
    version: Option<&'static str>,
}

async fn send(socket: &mut WebSocket, text: String) -> bool {
    matches!(
        timeout(STALLED, socket.send(Message::Text(text.into()))).await,
        Ok(Ok(()))
    )
}

async fn say_you(socket: &mut WebSocket, you: &You) -> bool {
    match serde_json::to_string(you) {
        Ok(json) => send(socket, format!("{{\"you\":{json}}}")).await,
        Err(_) => false,
    }
}

async fn stranger(mut socket: WebSocket) {
    if say_you(&mut socket, &You::default()).await {
        part(socket).await;
    }
}

/// Closes a page that was told why. What it still sends is read until it closes too: a connection dropped with
/// something unread is reset, and on Windows the page may then never see what it was told.
async fn part(mut socket: WebSocket) {
    let _ = timeout(STALLED, async {
        if socket.send(Message::Close(None)).await.is_ok() {
            while let Some(Ok(_)) = socket.recv().await {}
        }
    })
    .await;
}

/// Follows a page until it closes or its device is put out.
async fn serve(mut socket: WebSocket, mut visit: Visit) {
    let shared = Arc::clone(&visit.place.0);
    let mut changes = shared.devices.changes();
    let mut scenes = shared.scene.subscribe();
    let mut ping = interval(PING_EVERY);
    let mut heard = Instant::now();
    let mut budget = Budget::new();
    let mut you: Option<You> = None;
    let mut shown: Option<Arc<Scene>> = None;
    loop {
        let Ok(scene) = scenes
            .wait_for(Option::is_some)
            .await
            .map(|scene| scene.clone())
        else {
            return;
        };
        let scene = scene.unwrap_or_default();
        // Who the device is and what it may see are looked up afresh each time round.
        changes.borrow_and_update();
        let now = shared
            .devices
            .get(&visit.id)
            .map_or_else(You::default, |device| {
                let approved = device.access == Access::Approved;
                let mode = scene.mode.filter(|_| approved);
                You {
                    access: Some(device.access),
                    role: mode.map_or(Role::None, |mode| device.role(mode)),
                    mode,
                    name: device.name,
                    code: device.code,
                    version: approved.then(|| shared.show.version()),
                }
            });
        let role = now.role;
        if you.as_ref() != Some(&now) {
            visit.let_go(role);
            let out = !matches!(now.access, Some(Access::Pending | Access::Approved));
            if !say_you(&mut socket, &now).await {
                return;
            }
            if out {
                drop(visit);
                return part(socket).await;
            }
            // The page starts over.
            shown = None;
            you = Some(now);
        }
        if role >= Role::Viewer {
            if let Some(text) = difference(shown.as_deref(), &scene)
                && !send(&mut socket, text).await
            {
                return;
            }
            shown = Some(Arc::clone(&scene));
        }

        tokio::select! {
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return };
                heard = Instant::now();
                if !budget.spend() {
                    return;
                }
                if let Message::Text(text) = message
                    && let Ok(action) = serde_json::from_str::<Action>(&text)
                    && scene.mode == Some(action.needs().0)
                {
                    // The operator may have changed the role since the loop went round.
                    let role = shared
                        .devices
                        .get(&visit.id)
                        .filter(|device| device.access == Access::Approved)
                        .map_or(Role::None, |device| device.role(action.needs().0));
                    visit.ask(action, role);
                }
            }
            _ = scenes.changed() => {}
            _ = changes.changed() => {}
            _ = ping.tick() => {
                let ping = socket.send(Message::Ping(Default::default()));
                if heard.elapsed() > SILENT_FOR || !matches!(timeout(STALLED, ping).await, Ok(Ok(()))) {
                    return;
                }
            }
        }
    }
}

/// The parts of `scene` that `shown` did not have like that.
fn difference(shown: Option<&Scene>, scene: &Scene) -> Option<String> {
    let parts: Vec<String> = scene
        .parts
        .iter()
        .filter(|part| shown.is_none_or(|shown| !shown.parts.contains(part)))
        .map(|(name, json)| format!("\"{name}\":{json}"))
        .collect();
    (!parts.is_empty()).then(|| format!("{{\"set\":{{{}}}}}", parts.join(",")))
}

/// How many messages a page may still send this second.
struct Budget {
    left: u32,
    since: Instant,
}

impl Budget {
    fn new() -> Self {
        Self {
            left: MAX_RATE,
            since: Instant::now(),
        }
    }

    fn spend(&mut self) -> bool {
        if self.since.elapsed() >= Duration::from_secs(1) {
            *self = Self::new();
        }
        self.left = self.left.saturating_sub(1);
        self.left > 0
    }
}
