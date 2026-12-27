# xhape-midi2

Xhape's own MIDI port on Windows, through Windows MIDI Services. What Xhape must do because it ships a preview is in
[docs/releasing.md](../../docs/releasing.md#the-preview-of-windows-midi-services).

## Tests

`src/ump.rs` is tested everywhere. `tests/port.rs` opens the port and talks with it through WinMM: it needs Windows 11 25H2 and
the files of `scripts/fetch-midi2.ps1` beside the test program, as the `Windows MIDI port` job of the CI does.

## Writing `src/bindings.rs` again

Only when the API changes. With the `.winmd` of the NuGet package (`ref/native`) and `windows-bindgen` 0.65, which goes with
`windows-core` 0.62, call `windows_bindgen::bindgen` with:

```
--in Windows.Devices.Midi2.winmd default --out bindings.rs --flat --no-allow --filter
Windows.Foundation.TypedEventHandler
Windows.Devices.Midi2.{MidiApi, MidiSession, MidiEndpointConnection, IMidiMessageReceivedEventSource,
  MidiMessageReceivedEventArgs, IMidiEndpointMessageProcessingPlugin, MidiMessageProcessingPluginAddResult, MidiGroup,
  MidiSendMessageResults}
Windows.Devices.Midi2.Enumeration.{MidiFunctionBlock, MidiFunctionBlockDirection,
  MidiFunctionBlockRepresentsMidi10Connection, MidiDeclaredEndpointInfo}
Windows.Devices.Midi2.Transports.Virtual.{MidiVirtualDevice, MidiVirtualDeviceCreationConfig, MidiVirtualDeviceManager}
```

(each name written in full). Then make the static methods that hold a `debug_assert!` answer with
`windows_core::Result<T>` and end in `Ok(...)`: that version writes them as if finding the library could not fail, which does
not compile.
