//! The port: a virtual device of Windows MIDI Services.

use std::mem::ManuallyDrop;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_core::{HSTRING, Ref};

use crate::bindings::*;
use crate::ump::{self, Decoder};

/// Windows 11 25H2. The one before has the service too, but Microsoft does not support the API there.
const FIRST_BUILD: u32 = 26_200;

/// How long the MIDI service can take to be ready after it starts.
const SERVICE_START: Duration = Duration::from_secs(60);

/// The port, open for the other programs until this one ends. Dropping it does not close it: this preview can wait forever
/// there, while the service closes by itself what belonged to a program that has ended.
pub struct Port {
    connection: ManuallyDrop<MidiEndpointConnection>,
    // The connection belongs to the session, and the service answers for the device.
    _kept: ManuallyDrop<(MidiSession, MidiVirtualDevice)>,
}

impl Port {
    /// Opens a port called `name` and calls `on` with each MIDI 1.0 message the other programs send to it, on a thread of
    /// the system. The error says why there is none.
    pub fn open(name: &str, on: impl Fn(&[u8]) + Send + Sync + 'static) -> Result<Self, String> {
        let build = windows_build();
        if build < FIRST_BUILD {
            return Err(format!(
                "it needs Windows 11 25H2 (build {FIRST_BUILD}), and this is build {build}"
            ));
        }
        let failed = |what: &'static str| move |err: windows_core::Error| format!("{what}: {err}");
        if !MidiApi::EnsureServiceAvailable().map_err(failed("Windows.Devices.Midi2"))? {
            return Err("Windows MIDI Services is off".into());
        }
        let config = config(name).map_err(failed("the port cannot be described"))?;
        let create = || {
            MidiVirtualDeviceManager::CreateVirtualDevice(&config)
                .map_err(failed("the port cannot be created"))
        };
        // The service starts with its first program, and answers before it can create devices when that takes over 10 s.
        let start = Instant::now();
        let device = loop {
            if let Some(device) = create()? {
                break device;
            }
            if start.elapsed() > SERVICE_START {
                return Err("the MIDI service did not create the port".into());
            }
            std::thread::sleep(Duration::from_secs(1));
        };
        let session = MidiSession::Create(&HSTRING::from(name))
            .map_err(failed("no MIDI session"))?
            .ok_or("the MIDI service opened no session")?;
        let connection = session
            .CreateEndpointConnection(&device.DeviceEndpointDeviceId())
            .ok_or("the MIDI service did not connect to the port")?;

        let decoder = Mutex::new(Decoder::default());
        connection
            .MessageReceived(&TypedEventHandler::new(
                move |_, message: Ref<'_, MidiMessageReceivedEventArgs>| {
                    let mut words = [0; 4];
                    let [a, b, c, d] = &mut words;
                    let count = usize::from(message.ok()?.FillWords(a, b, c, d)).min(4);
                    decoder
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .feed(&words[..count], &on);
                    Ok(())
                },
            ))
            .map_err(failed("the port cannot be heard"))?;
        // Without it the port would send but never hear.
        if connection.AddMessageProcessingPlugin(&device)
            != MidiMessageProcessingPluginAddResult::Succeeded
        {
            return Err("the port did not take its device".into());
        }
        if !connection.Open() {
            return Err("the port cannot be opened".into());
        }
        Ok(Self {
            connection: ManuallyDrop::new(connection),
            _kept: ManuallyDrop::new((session, device)),
        })
    }

    /// Sends one MIDI 1.0 message to the programs that listen. `false` when it did not go out whole.
    pub fn send(&self, message: &[u8]) -> bool {
        // A timestamp of 0 is now.
        ump::encode(message, |words| {
            let sent = match *words {
                [a] => self.connection.SendSingleMessageWords(0, a),
                [a, b] => self.connection.SendSingleMessageWords2(0, a, b),
                _ => return false,
            };
            sent.contains(MidiSendMessageResults::Succeeded)
        })
    }

    /// Whether the API is the preview Xhape ships, and not the one of Windows.
    pub fn is_preview() -> bool {
        MidiApi::IsSystemProvided().is_ok_and(|system| !system)
    }
}

/// One MIDI 1.0 port in each direction, which programs of any MIDI interface of Windows see.
fn config(name: &str) -> windows_core::Result<MidiVirtualDeviceCreationConfig> {
    let name = HSTRING::from(name);
    let endpoint = MidiDeclaredEndpointInfo::new()?;
    endpoint.SetName(&name);
    endpoint.SetProductInstanceId(&HSTRING::from("XHAPE-VIRTUAL-PORT"));
    endpoint.SetSupportsMidi10Protocol(true);
    endpoint.SetSpecificationVersionMajor(1);
    endpoint.SetSpecificationVersionMinor(1);
    endpoint.SetHasStaticFunctionBlocks(true);

    let block = MidiFunctionBlock::new()?;
    block.SetNumber(0);
    block.SetIsActive(true);
    block.SetName(&name);
    block.SetFirstGroup(&MidiGroup::CreateInstance(0)?);
    block.SetGroupCount(1);
    block.SetDirection(MidiFunctionBlockDirection::Bidirectional);
    block.SetRepresentsMidi10Connection(
        MidiFunctionBlockRepresentsMidi10Connection::YesBandwidthUnrestricted,
    );

    let config = MidiVirtualDeviceCreationConfig::CreateInstance(
        &name,
        &HSTRING::from("MIDI to and from Xhape"),
        &HSTRING::from("Xhape"),
        &endpoint,
    )?;
    if let Some(blocks) = config.FunctionBlocks() {
        blocks.Append(&block)?;
    }
    Ok(config)
}

/// The build of Windows, which `GetVersionEx` hides from a program without a manifest.
fn windows_build() -> u32 {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(version: *mut Version) -> i32;
    }
    let mut version = Version {
        size: size_of::<Version>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: a structure of the documented layout, with its own size in it.
    unsafe { RtlGetVersion(&mut version) };
    version.build
}
