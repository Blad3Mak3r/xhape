use std::sync::atomic::AtomicBool;

use str0m::media::{Direction, MediaKind, MediaTime};

use super::*;

const RED: &[u8] = include_bytes!("../../xhape-capture/tests/red.vp8");
const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// A browser that sends the same picture again and again.
struct Phone {
    rtc: Rtc,
    socket: UdpSocket,
    video: Mid,
    pictures: u64,
}

impl Phone {
    /// Joins as `device`, and may go on while `allowed`.
    fn join(device: &str, name: &str, allowed: Arc<AtomicBool>) -> Self {
        let socket = UdpSocket::bind((HERE, 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut rtc = config().build(Instant::now());
        rtc.add_local_candidate(
            Candidate::host(socket.local_addr().unwrap(), Protocol::Udp).unwrap(),
        );
        let mut api = rtc.sdp_api();
        let video = api.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
        let (offer, pending) = api.apply().unwrap();
        let may_go_on = move || allowed.load(Ordering::Relaxed);
        let answer = join(device, name, HERE, &offer.to_sdp_string(), may_go_on).unwrap();
        let answer = str0m::change::SdpAnswer::from_sdp_string(&answer).unwrap();
        rtc.sdp_api().accept_answer(pending, answer).unwrap();
        Self {
            rtc,
            socket,
            video,
            pictures: 0,
        }
    }

    /// Sends until `done` or five seconds pass; whether it was done.
    fn send_until(&mut self, done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        let mut buffer = [0; 2000];
        while start.elapsed() < Duration::from_secs(5) {
            if done() {
                return true;
            }
            loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(sent) => {
                        let _ = self.socket.send_to(&sent.contents, sent.destination);
                    }
                    Output::Event(_) => {}
                }
            }
            if let Ok((length, source)) = self.socket.recv_from(&mut buffer) {
                let received = Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: self.socket.local_addr().unwrap(),
                    contents: buffer[..length].try_into().unwrap(),
                };
                self.rtc
                    .handle_input(Input::Receive(Instant::now(), received))
                    .unwrap();
            } else {
                self.rtc
                    .handle_input(Input::Timeout(Instant::now()))
                    .unwrap();
                self.write();
            }
        }
        false
    }

    fn write(&mut self) {
        if !self.rtc.is_connected() {
            return;
        }
        let Some(writer) = self.rtc.writer(self.video) else {
            return;
        };
        let vp8 = writer
            .payload_params()
            .find(|params| params.spec().codec == Codec::Vp8)
            .unwrap()
            .pt();
        self.pictures += 1;
        let time = MediaTime::from_90khz(self.pictures * 3000);
        writer.write(vp8, Instant::now(), time, RED).unwrap();
    }
}

fn is_in(name: &str) -> bool {
    sources().iter().any(|source| source == name)
}

#[test]
fn a_camera_should_show_until_it_may_no_longer() {
    let allowed = Arc::new(AtomicBool::new(true));
    let mut phone = Phone::join("a", "Ana's phone", Arc::clone(&allowed));
    assert!(is_in("Ana's phone"));
    let receiver = Receiver::start("Ana's phone");
    assert!(phone.send_until(|| receiver.latest().is_some()));
    let first = receiver.latest().unwrap();
    assert_eq!((first.width, first.height), (16, 16));
    assert!(phone.send_until(|| receiver.latest().unwrap().index > first.index));

    allowed.store(false, Ordering::Relaxed);
    assert!(phone.send_until(|| !is_in("Ana's phone")));
    assert!(receiver.latest().is_some(), "the last picture stays");

    // It finds the same camera when it comes back.
    let last = receiver.latest().unwrap().index;
    allowed.store(true, Ordering::Relaxed);
    let mut phone = Phone::join("a", "Ana's phone", allowed);
    assert!(phone.send_until(|| receiver.latest().unwrap().index > last));
}

#[test]
fn pictures_that_nobody_wants_should_not_be_decoded() {
    let mut phone = Phone::join("b", "Unwanted", Arc::new(AtomicBool::new(true)));
    let latest = || {
        let cameras = lock(&CAMERAS);
        let camera = cameras.iter().find(|camera| camera.name == "Unwanted");
        camera.and_then(|camera| lock(&camera.latest).clone())
    };
    // A busy machine can take more than a second to connect.
    let start = Instant::now();
    while phone.pictures < 10 && start.elapsed() < Duration::from_secs(10) {
        let round = Instant::now();
        phone.send_until(|| round.elapsed() > Duration::from_millis(200));
    }
    assert!(phone.pictures > 0 && latest().is_none());
    let _receiver = Receiver::start("Unwanted");
    assert!(phone.send_until(|| latest().is_some()));
}

#[test]
fn cameras_should_have_different_names_and_devices() {
    let yes = || Arc::new(AtomicBool::new(true));
    let _first = Phone::join("c", "Twin", yes());
    let _second = Phone::join("d", "Twin", yes());
    assert!(is_in("Twin") && is_in("Twin (2)"));
    let _again = Phone::join("c", "Twin", yes());
    assert!(
        !is_in("Twin (3)"),
        "a device that joins again takes its own place"
    );
}

#[test]
fn what_is_not_an_offer_should_be_refused() {
    assert_eq!(
        join("e", "Nothing", HERE, "hello", || true),
        Err(Refused::Offer)
    );
    assert!(!is_in("Nothing"));
}

#[test]
fn the_browser_should_be_told_to_begin_with_a_sharp_picture() {
    let answer = "m=video 9 UDP/TLS/RTP/SAVPF 100 101 96\r\na=rtpmap:100 H264/90000\r\na=rtpmap:101 rtx/90000\r\n\
                  a=rtpmap:96 VP8/90000\r\n";
    let said = ramped(answer);
    assert!(said.contains(&format!("H264/90000\r\na=fmtp:100 {RAMP}\r\n")));
    assert!(said.contains(&format!("VP8/90000\r\na=fmtp:96 {RAMP}\r\n")));
    assert_eq!(said.matches(RAMP).count(), 2);
}
