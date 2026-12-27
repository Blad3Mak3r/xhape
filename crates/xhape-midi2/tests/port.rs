//! The port with the real MIDI service and a program of the MIDI interface of always (WinMM). It needs Windows 11 25H2 and the
//! library of `scripts/fetch-midi2.ps1` beside the test; elsewhere there is nothing to test, unless `XHAPE_MIDI2_TEST` is set.
#![cfg(windows)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiOutput};
use xhape_midi2::Port;

const NAME: &str = "Xhape virtual port";
const WAIT: Duration = Duration::from_secs(10);

/// Asks until there is an answer: the ports of WinMM appear a moment after the service has them.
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

#[test]
fn another_program_should_find_the_port_and_talk_with_it() {
    let (to_xhape, heard) = mpsc::channel();
    let port = match Port::open(NAME, move |bytes| {
        let _ = to_xhape.send(bytes.to_vec());
    }) {
        Ok(port) => port,
        Err(why) => {
            assert!(std::env::var_os("XHAPE_MIDI2_TEST").is_none(), "{why}");
            println!("no port here: {why}");
            return;
        }
    };
    let sysex = [0xF0, 0x7F, 0x7F, 1, 1, 0x21, 2, 3, 4, 0xF7];
    let messages: [&[u8]; 4] = [&[0x90, 60, 100], &[0xF1, 0x23], &[0xF8], &sysex];

    let (to_program, received) = mpsc::channel();
    let input = wait_for(|| {
        let mut client = MidiInput::new("test").ok()?;
        client.ignore(Ignore::None);
        let names: Vec<_> = client.ports().iter().map(|p| client.port_name(p)).collect();
        println!("inputs: {names:?}");
        let source = client
            .ports()
            .into_iter()
            .find(|p| client.port_name(p).is_ok_and(|n| n.contains(NAME)))?;
        let to_program = to_program.clone();
        let hear = move |_, bytes: &[u8], _: &mut ()| drop(to_program.send(bytes.to_vec()));
        client.connect(&source, "in", hear, ()).ok()
    })
    .expect("WinMM lists the port as an input");
    let mut output = wait_for(|| {
        let client = MidiOutput::new("test").ok()?;
        let names: Vec<_> = client.ports().iter().map(|p| client.port_name(p)).collect();
        println!("outputs: {names:?}");
        let sink = client
            .ports()
            .into_iter()
            .find(|p| client.port_name(p).is_ok_and(|n| n.contains(NAME)))?;
        client.connect(&sink, "out").ok()
    })
    .expect("WinMM lists the port as an output");

    println!("connected");
    for message in messages {
        assert!(port.send(message), "{message:02X?} is sent");
        assert_eq!(received.recv_timeout(WAIT).as_deref(), Ok(message));
        println!("heard from Xhape: {message:02X?}");
    }
    for message in messages {
        output.send(message).unwrap();
        assert_eq!(heard.recv_timeout(WAIT).as_deref(), Ok(message));
        println!("heard by Xhape: {message:02X?}");
    }

    drop(input);
    println!("input closed");
    drop(output);
    println!("output closed");
    drop(port);
    println!("port closed");
    let gone = wait_for(|| {
        let client = MidiInput::new("test").ok()?;
        let still = client
            .ports()
            .iter()
            .any(|p| client.port_name(p).is_ok_and(|n| n.contains(NAME)));
        (!still).then_some(())
    });
    assert!(gone.is_some(), "the port goes away when it is closed");
}
