//! The port with the real MIDI service and a program of the MIDI interface of always (WinMM). It needs Windows 11 25H2 and the
//! library of `scripts/fetch-midi2.ps1` beside the test; elsewhere there is nothing to test, unless `XHAPE_MIDI2_TEST` is set.
#![cfg(windows)]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiOutput};
use xhape_midi2::Port;

const NAME: &str = "Xhape virtual port";
const WAIT: Duration = Duration::from_secs(10);
const OPEN: &str = "the port is open";
const NO_PORT: &str = "no port here: ";

/// Set in the process that has the port.
const OWNER: &str = "XHAPE_MIDI2_OWNER";

/// Asks until there is an answer: what the service does reaches WinMM a moment later.
fn wait_for<T>(mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(answer) = ask() {
            return Some(answer);
        }
        if start.elapsed() > WAIT {
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Opens the port and sends back what it hears, until its standard input closes.
fn own_the_port() {
    let (hear, heard) = mpsc::channel();
    let end = hear.clone();
    let port = match Port::open(NAME, move |bytes| {
        let _ = hear.send(Some(bytes.to_vec()));
    }) {
        Ok(port) => port,
        Err(why) => return println!("\n{NO_PORT}{why}"),
    };
    println!("\n{OPEN}");
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_line(&mut String::new());
        let _ = end.send(None);
    });
    while let Ok(Some(message)) = heard.recv() {
        assert!(port.send(&message), "{message:02X?} is sent");
    }
}

#[test]
fn another_program_should_find_the_port_and_talk_with_it() {
    if std::env::var_os(OWNER).is_some() {
        return own_the_port();
    }
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--nocapture"])
        .arg("another_program_should_find_the_port_and_talk_with_it")
        .env(OWNER, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(owner.stdout.take().unwrap()).lines();
    let answer = lines
        .by_ref()
        .map_while(Result::ok)
        .find(|line| line == OPEN || line.starts_with(NO_PORT))
        .expect("the other process says how it went");
    if answer != OPEN {
        owner.wait().unwrap();
        assert!(std::env::var_os("XHAPE_MIDI2_TEST").is_none(), "{answer}");
        return println!("{answer}");
    }

    let (hear, heard) = mpsc::channel();
    let input = wait_for(|| {
        let mut client = MidiInput::new("test").ok()?;
        client.ignore(Ignore::None);
        let source = client
            .ports()
            .into_iter()
            .find(|port| client.port_name(port).is_ok_and(|name| name == NAME))?;
        let hear = hear.clone();
        let on = move |_, bytes: &[u8], _: &mut ()| drop(hear.send(bytes.to_vec()));
        client.connect(&source, "in", on, ()).ok()
    })
    .expect("WinMM lists the port as an input");
    let mut output = wait_for(|| {
        let client = MidiOutput::new("test").ok()?;
        let sink = client
            .ports()
            .into_iter()
            .find(|port| client.port_name(port).is_ok_and(|name| name == NAME))?;
        client.connect(&sink, "out").ok()
    })
    .expect("WinMM lists the port as an output");

    let sysex = [0xF0, 0x7F, 0x7F, 1, 1, 0x21, 2, 3, 4, 0xF7];
    let messages: [&[u8]; 4] = [&[0x90, 60, 100], &[0xF1, 0x23], &[0xF8], &sysex];
    for message in messages {
        output.send(message).unwrap();
        assert_eq!(heard.recv_timeout(WAIT).as_deref(), Ok(message));
    }
    drop((input, output));

    drop(owner.stdin.take());
    let ended = wait_for(|| owner.try_wait().unwrap());
    if ended.is_none() {
        owner.kill().unwrap();
    }
    assert!(
        ended.is_some_and(|status| status.success()),
        "the program that has the port ends by itself: {ended:?}"
    );
    let gone = wait_for(|| {
        let client = MidiInput::new("test").ok()?;
        let listed = |port| client.port_name(port).is_ok_and(|name| name == NAME);
        (!client.ports().iter().any(listed)).then_some(())
    });
    assert!(gone.is_some(), "the port goes away with its program");
}
