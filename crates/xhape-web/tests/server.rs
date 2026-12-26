//! The server with a made-up show, over real sockets of this computer.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use xhape_web::{
    Action, Board, CameraOffer, CameraRefused, Certificates, Devices, Fader, Mode, Role, Scene,
    Server, Show,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fake {
    scene: Mutex<Scene>,
    done: Mutex<Vec<Action>>,
    cameras: Mutex<Vec<CameraOffer>>,
}

impl Show for Fake {
    fn version(&self) -> &'static str {
        "1.2.3"
    }

    fn scene(&self) -> Scene {
        self.scene.lock().unwrap().clone()
    }

    fn picture(&self, clip: &str) -> Option<Vec<u8>> {
        (clip == "c").then(|| b"picture".to_vec())
    }

    fn act(&self, action: Action) {
        self.done.lock().unwrap().push(action);
    }

    fn camera(&self, camera: CameraOffer) -> Result<String, CameraRefused> {
        let answer = format!("answer to {}", camera.offer);
        self.cameras.lock().unwrap().push(camera);
        Ok(answer)
    }

    fn devices_changed(&self) {}
}

struct Bench {
    show: Arc<Fake>,
    devices: Arc<Devices>,
    certificates: Arc<Certificates>,
    server: Server,
}

impl Bench {
    fn new(mode: Mode) -> Self {
        let show = Arc::new(Fake {
            scene: Mutex::new(Scene {
                mode: Some(mode),
                parts: vec![("a", "1".into()), ("b", "2".into())],
            }),
            done: Mutex::default(),
            cameras: Mutex::default(),
        });
        let devices = Arc::new(Devices::new(Vec::new()));
        let certificates = Arc::new(Certificates::new(None, |_| {}).unwrap());
        let server = Server::start(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            Arc::clone(&devices),
            Arc::clone(&certificates),
            Arc::clone(&show) as Arc<dyn Show>,
        )
        .unwrap();
        Self {
            show,
            devices,
            certificates,
            server,
        }
    }

    /// Sends `request` with its lines as they are and answers all that comes back.
    async fn raw(&self, request: &str) -> String {
        let mut stream = TcpStream::connect(self.server.address()).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    /// As [`Self::raw`], over HTTPS, trusting only the authority of the server.
    async fn encrypted(&self, request: &str) -> String {
        self.encrypted_to("127.0.0.1", request).await
    }

    /// As [`Self::encrypted`], calling the server `name`, which has to be in its certificate.
    async fn encrypted_to(&self, name: &str, request: &str) -> String {
        let page = "GET /certificate.crt HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
        let mut stream = TcpStream::connect(self.server.address()).await.unwrap();
        stream.write_all(page.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        let head = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(answer.split_off(head + 4).into()).unwrap();
        let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let stream = TcpStream::connect(self.server.address()).await.unwrap();
        let mut stream = TlsConnector::from(Arc::new(config))
            .connect(name.to_owned().try_into().unwrap(), stream)
            .await
            .unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    async fn post(&self, host: &str, origin: &str, body: &str) -> String {
        self.raw(&format!(
            "POST /sign-in HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await
    }

    /// Signs a device in and answers its cookie.
    async fn sign_in(&self) -> String {
        let host = self.server.address().to_string();
        let answer = self
            .post(&host, &format!("http://{host}"), r#"{"name":"Phone"}"#)
            .await;
        let line = answer
            .lines()
            .find(|line| line.starts_with("set-cookie:"))
            .unwrap_or_else(|| panic!("no cookie in {answer}"));
        assert!(line.contains("HttpOnly") && line.contains("SameSite=Strict"));
        line["set-cookie: ".len()..]
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    async fn open(&self, cookie: &str) -> Socket {
        let host = self.server.address();
        let mut request = format!("ws://{host}/ws").into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("Origin", format!("http://{host}").parse().unwrap());
        headers.insert("Cookie", cookie.parse().unwrap());
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }

    /// A device let in with `role`, that was told of it.
    async fn enter(&self, mode: Mode, role: Role) -> (Socket, String) {
        let cookie = self.sign_in().await;
        let mut socket = self.open(&cookie).await;
        assert_eq!(hear(&mut socket, "you").await["access"], "pending");
        let id = self.devices.list()[0].id.clone();
        self.devices.approve(&id, mode, role);
        let you = hear(&mut socket, "you").await;
        assert_eq!(you["access"], "approved");
        assert_eq!(you["version"], "1.2.3");
        (socket, id)
    }

    async fn did(&self, count: usize) -> Vec<Action> {
        let start = Instant::now();
        loop {
            let done = self.show.done.lock().unwrap().clone();
            if done.len() >= count || start.elapsed() > Duration::from_secs(5) {
                return done;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// The next message that has `key`.
async fn hear(socket: &mut Socket, key: &str) -> Value {
    let next = async {
        loop {
            match socket.next().await.unwrap().unwrap() {
                Message::Text(text) => {
                    let mut value: Value = serde_json::from_str(&text).unwrap();
                    if value.get(key).is_some() {
                        return value[key].take();
                    }
                }
                Message::Close(_) => panic!("closed before {key}"),
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), next)
        .await
        .unwrap_or_else(|_| panic!("no {key}"))
}

async fn ask(socket: &mut Socket, json: &str) {
    socket.send(Message::Text(json.into())).await.unwrap();
}

#[tokio::test]
async fn a_device_that_waits_should_see_nothing_of_the_show() {
    let bench = Bench::new(Mode::Cue);
    let cookie = bench.sign_in().await;
    let mut socket = bench.open(&cookie).await;
    let you = hear(&mut socket, "you").await;
    assert_eq!(you["code"], bench.devices.list()[0].code);
    assert_eq!(you["mode"], Value::Null);
    assert_eq!(you["version"], Value::Null);
    ask(&mut socket, r#"{"do":"go"}"#).await;
    let quiet = tokio::time::timeout(Duration::from_millis(400), hear(&mut socket, "set")).await;
    assert!(quiet.is_err());
    assert_eq!(bench.did(0).await, []);
}

#[tokio::test]
async fn a_viewer_should_hear_the_changes_and_ask_for_nothing() {
    let bench = Bench::new(Mode::Cue);
    let (mut socket, id) = bench.enter(Mode::Cue, Role::Viewer).await;
    assert_eq!(
        hear(&mut socket, "set").await.to_string(),
        r#"{"a":1,"b":2}"#
    );
    bench.show.scene.lock().unwrap().parts[1].1 = "3".into();
    assert_eq!(hear(&mut socket, "set").await.to_string(), r#"{"b":3}"#);

    ask(&mut socket, r#"{"do":"go"}"#).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    bench.devices.set_role(&id, Mode::Cue, Role::Operator);
    assert_eq!(hear(&mut socket, "you").await["role"], "operator");
    ask(&mut socket, r#"{"do":"stop"}"#).await;
    assert_eq!(bench.did(1).await, [Action::Stop]);
}

#[tokio::test]
async fn a_launcher_should_not_move_faders_and_should_let_go_when_it_is_lost() {
    let bench = Bench::new(Mode::Vj);
    let (mut socket, _) = bench.enter(Mode::Vj, Role::Launcher).await;
    for json in [
        r#"{"do":"fader","layer":"l","fader":"master","value":0.5}"#,
        r#"{"do":"tempo","key":"plus"}"#,
        r#"{"do":"go"}"#,
        r#"{"do":"release","clip":"other"}"#,
        r#"nonsense"#,
        r#"{"do":"press","clip":"c"}"#,
    ] {
        ask(&mut socket, json).await;
    }
    let press = Action::Press { clip: "c".into() };
    assert_eq!(bench.did(1).await, std::slice::from_ref(&press));
    drop(socket);
    let release = Action::Release { clip: "c".into() };
    assert_eq!(bench.did(2).await, [press, release]);
}

#[tokio::test]
async fn an_operator_should_move_faders_within_their_range() {
    let bench = Bench::new(Mode::Vj);
    let (mut socket, _) = bench.enter(Mode::Vj, Role::Operator).await;
    ask(&mut socket, r#"{"do":"master","value":7}"#).await;
    ask(
        &mut socket,
        r#"{"do":"groupFader","group":"g","fader":"audio","value":0.5}"#,
    )
    .await;
    ask(
        &mut socket,
        r#"{"do":"fader","layer":"l","fader":"audio","value":0.5}"#,
    )
    .await;
    let moved = Action::Fader {
        layer: "l".into(),
        fader: Fader::Audio,
        value: 0.5,
    };
    assert_eq!(bench.did(1).await, [moved]);
}

#[tokio::test]
async fn a_nudge_should_end_when_the_device_may_not_hold_it() {
    let bench = Bench::new(Mode::Vj);
    let (mut socket, id) = bench.enter(Mode::Vj, Role::Operator).await;
    for json in [
        r#"{"do":"nudge","direction":0}"#,
        r#"{"do":"nudge","direction":2}"#,
        r#"{"do":"nudge","direction":1}"#,
    ] {
        ask(&mut socket, json).await;
    }
    let nudge = |direction| Action::Nudge { direction };
    assert_eq!(bench.did(1).await, [nudge(1)]);
    bench.devices.set_role(&id, Mode::Vj, Role::Launcher);
    assert_eq!(bench.did(2).await, [nudge(1), nudge(0)]);
    bench.devices.set_role(&id, Mode::Vj, Role::Operator);
    while hear(&mut socket, "you").await["role"] != "operator" {}
    ask(&mut socket, r#"{"do":"nudge","direction":-1}"#).await;
    assert_eq!(bench.did(3).await[2..], [nudge(-1)]);
    drop(socket);
    assert_eq!(bench.did(4).await[3..], [nudge(0)]);
}

#[tokio::test]
async fn an_operator_should_tap_the_tempo_and_turn_knobs() {
    let bench = Bench::new(Mode::Vj);
    let (mut socket, _) = bench.enter(Mode::Vj, Role::Operator).await;
    for json in [
        r#"{"do":"tap","taps":[1]}"#,
        r#"{"do":"tap","taps":[1,2,3,4,5,6,7,8,9]}"#,
        r#"{"do":"tap","taps":[0,500.5]}"#,
        r#"{"do":"knob","board":"composition","knob":0,"value":2}"#,
        r#"{"do":"knob","board":{"layer":"l"},"knob":1,"value":0.5}"#,
    ] {
        ask(&mut socket, json).await;
    }
    let tap = Action::Tap {
        taps: vec![0.0, 500.5],
    };
    let knob = Action::Knob {
        board: Board::Layer("l".into()),
        knob: 1,
        value: 0.5,
    };
    assert_eq!(bench.did(2).await, [tap, knob]);
}

#[tokio::test]
async fn a_picture_should_be_for_who_may_see_the_grid() {
    let bench = Bench::new(Mode::Vj);
    let cookie = bench.sign_in().await;
    let get = async |clip: &str| {
        let host = bench.server.address();
        bench
            .raw(&format!(
                "GET /picture/{clip}?v=1 HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
            ))
            .await
    };
    let mut socket = bench.open(&cookie).await;
    hear(&mut socket, "you").await;
    assert!(get("c").await.starts_with("HTTP/1.1 403"), "it waits");
    let id = bench.devices.list()[0].id.clone();
    bench.devices.approve(&id, Mode::Cue, Role::Operator);
    assert!(
        get("c").await.starts_with("HTTP/1.1 403"),
        "not in this mode"
    );
    bench.devices.set_role(&id, Mode::Vj, Role::Viewer);
    let answer = get("c").await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("picture"));
    assert!(get("other").await.starts_with("HTTP/1.1 404"));
}

#[tokio::test]
async fn a_device_put_out_should_be_a_stranger() {
    let bench = Bench::new(Mode::Vj);
    let cookie = bench.sign_in().await;
    let mut socket = bench.open(&cookie).await;
    hear(&mut socket, "you").await;
    let id = bench.devices.list()[0].id.clone();
    bench.devices.forget(&id);
    assert_eq!(hear(&mut socket, "you").await["access"], Value::Null);
    let mut again = bench.open(&cookie).await;
    assert_eq!(hear(&mut again, "you").await["access"], Value::Null);
}

#[tokio::test]
async fn other_sites_should_be_turned_away() {
    let bench = Bench::new(Mode::Cue);
    let host = bench.server.address().to_string();
    let ours = format!("http://{host}");
    for (host, origin) in [
        ("evil.example", "http://evil.example"),
        (host.as_str(), "http://evil.example"),
        (host.as_str(), "null"),
        ("", ours.as_str()),
    ] {
        let answer = bench.post(host, origin, r#"{"name":"x"}"#).await;
        assert!(
            answer.starts_with("HTTP/1.1 403"),
            "{host} {origin}: {answer}"
        );
    }
    assert!(bench.devices.list().is_empty());
    let page = format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    assert!(bench.raw(&page).await.starts_with("HTTP/1.1 200"));
}

#[tokio::test]
async fn the_server_should_give_its_port_back() {
    let bench = Bench::new(Mode::Cue);
    let address = bench.server.address();
    let cookie = bench.sign_in().await;
    let _socket = bench.open(&cookie).await;
    drop(bench);
    std::net::TcpListener::bind(address).unwrap();
}

#[tokio::test]
async fn the_same_port_should_speak_https() {
    let bench = Bench::new(Mode::Vj);
    let host = bench.server.address();
    let page = format!("GET /camera HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    assert!(bench.encrypted(&page).await.contains("/camera.js"));
    // The page over HTTP is another site for the one over HTTPS.
    let offer = |origin: &str| {
        format!(
            "POST /camera HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\n\
             Content-Length: 0\r\n\r\n"
        )
    };
    let theirs = bench.encrypted(&offer(&format!("http://{host}"))).await;
    assert!(theirs.starts_with("HTTP/1.1 403") && !theirs.contains("access"));
    let ours = bench.encrypted(&offer(&format!("https://{host}"))).await;
    assert!(ours.starts_with("HTTP/1.1 403") && ours.ends_with("\"access\""));
}

#[tokio::test]
async fn the_name_of_the_computer_should_be_as_good_as_its_address() {
    let bench = Bench::new(Mode::Cue);
    let host = bench.certificates.host();
    let ask =
        |host: &str| format!("GET /name HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let answer = bench
        .encrypted_to(&host, &ask(&format!("{host}:8090")))
        .await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with(&host));
    let another = bench.raw(&ask("another.local:8090")).await;
    assert!(another.starts_with("HTTP/1.1 403"));
}

#[tokio::test]
async fn the_pages_kept_in_a_device_should_all_be_there() {
    let bench = Bench::new(Mode::Cue);
    let host = bench.server.address();
    let ask =
        |path: &str| format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let worker = bench.raw(&ask("/worker.js")).await;
    let files = worker
        .lines()
        .find_map(|line| line.strip_prefix("const FILES = "))
        .unwrap();
    let files: Vec<String> = serde_json::from_str(files.trim_end_matches(';')).unwrap();
    assert!(files.iter().any(|path| path == "/"));
    let start = bench.raw(&ask("/")).await;
    for script in ["/app.js", "/manifest.webmanifest", "/icon-apple.png"] {
        assert!(start.contains(script) && files.iter().any(|path| path == script));
    }
}

#[tokio::test]
async fn a_camera_should_be_taken_only_while_its_role_allows_it() {
    let bench = Bench::new(Mode::Vj);
    let host = bench.server.address();
    let cookie = bench.sign_in().await;
    let id = bench.devices.list()[0].id.clone();
    let request = format!(
        "POST /camera HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nCookie: {cookie}\r\n\
         Connection: close\r\nContent-Type: application/sdp\r\nContent-Length: 5\r\n\r\noffer"
    );
    assert!(bench.encrypted(&request).await.starts_with("HTTP/1.1 403"));
    bench.devices.approve(&id, Mode::Cue, Role::Operator);
    assert!(bench.encrypted(&request).await.starts_with("HTTP/1.1 403"));
    assert_eq!(bench.devices.list()[0].online, 0);

    bench.devices.set_role(&id, Mode::Vj, Role::Camera);
    let answer = bench.encrypted(&request).await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("answer to offer"));
    let mut camera = bench.show.cameras.lock().unwrap().pop().unwrap();
    assert_eq!(
        (camera.name.as_str(), camera.local),
        ("Phone", Ipv4Addr::LOCALHOST)
    );
    assert!((camera.may_go_on)());
    assert_eq!(bench.devices.list()[0].online, 1);
    bench.devices.set_role(&id, Mode::Vj, Role::None);
    assert!(!(camera.may_go_on)());
    drop(camera);
    assert_eq!(bench.devices.list()[0].online, 0);
}

#[tokio::test]
async fn a_camera_should_not_see_the_grid() {
    let bench = Bench::new(Mode::Vj);
    let cookie = bench.sign_in().await;
    let id = bench.devices.list()[0].id.clone();
    bench.devices.approve(&id, Mode::Vj, Role::Camera);
    let mut socket = bench.open(&cookie).await;
    assert_eq!(hear(&mut socket, "you").await["role"], "camera");
    bench.show.scene.lock().unwrap().parts[0].1 = "3".into();
    bench.devices.set_role(&id, Mode::Vj, Role::Viewer);
    // The first thing after its first words is the change of role: nothing of the show came in between.
    let next = loop {
        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
            break text;
        }
    };
    assert!(next.contains("viewer"), "{next}");
}
