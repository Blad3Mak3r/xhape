# Privacy policy

This policy describes the Xhape desktop application. It does not cover third-party websites or services that you choose to use with it.

## Projects and local data

Xhape works with projects and media on your computer. A `.xhape` project can contain show information, notes, file paths and embedded media. Most imported media remains linked by path; generated speech is embedded when the project is saved. Xhape also stores preferences, recent project paths, recovery data and caches locally. Generated and imported voice recordings and their associated dialogue may be retained locally for recovery and undo. Files you save or collect to a shared folder or network drive are subject to that location's access controls.

Xhape can use audio and video input devices when you select them. A live input set to show only its people is processed on this computer; the component that does it (Microsoft's ONNX Runtime) can send usage data, and Xhape turns that off. Recordings and project contents remain under your control; sharing a project or recording may disclose its contents and linked paths.

## Network connections

- **Updates:** Opening About automatically checks GitHub Releases for an update. If you turn on "Check for updates automatically" in Preferences, which is off by default, Xhape also checks each time it starts with a network. Installing an available update downloads it from the release location. GitHub and any download host receive normal connection information, such as your IP address. See [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **ElevenLabs:** If you use the voice operator with your own API key, loading voices sends the key to ElevenLabs. Generating speech sends the key, selected voice identifier, model and text to ElevenLabs; pronunciation text is sent when supplied. ElevenLabs returns generated audio. Requests go directly to ElevenLabs and are subject to its [privacy policy](https://elevenlabs.io/privacy). Avoid submitting sensitive text unless you intend to share it with that service. The key is stored in the system credential store, or in memory for the session if you choose that option; it can be deleted in Preferences. It is not included in projects or diagnostic exports. See [Voice operator](https://xhape.app/docs/voice-operator).
- **Show networking:** If configured, OSC cues and feedback, Art-Net or sACN lighting, and remote-control responses send show data to network destinations or broadcast addresses. Enabled OSC and Art-Net inputs receive messages from the network. NDI, when its runtime is installed, looks for sources on the local network and at the addresses you type; a screen you send through NDI, with its sound, can be found and received by other computers there. Ableton Link, when enabled in a show, discovers peers on the local network and exchanges timing information. Other systems on the network may receive this traffic. See [Remote control](https://xhape.app/docs/remote-control), [DMX lighting](https://xhape.app/docs/dmx-lighting) and [VJ mode](https://xhape.app/docs/vj-mode#ableton-link).
- **Web remote:** When you turn it on in Preferences, other devices of the network can open a page served by this computer. While it is on, this computer answers to a name of its own (such as `xhape-1a2b.local`) on the local network. A device you let in receives the names, times and state of the show, without encryption unless it uses the web remote as an app. A device that sends its camera or its screen to a VJ show does it straight to this computer, encrypted, and Xhape shows the picture without keeping it. Its browser keeps one cookie that identifies it and, as an app, the pages without anything of the show. Xhape keeps, on this computer only, the name the device gave, its system and kind, its IP and MAC addresses, its roles and when it was last connected, until you log it out or lift its ban. See [Web remote](https://xhape.app/docs/web-remote).

Xhape does not include an analytics service or automatically upload diagnostic logs. Network services receive connection information as part of normal communication. Their own privacy policies and retention practices apply.

## Logs and diagnostics

Xhape writes rotating logs on the computer to help diagnose problems. Logs may include project and media paths, device names, errors, transport activity, and app and system information. Rotated logs older than 14 days are removed at startup; current logs and other files can remain longer. Help > Export diagnostics creates a local ZIP containing logs and a system and device report. Xhape does not send this ZIP automatically: review it before choosing to share it. See [Logging and diagnostics](https://xhape.app/docs/diagnostics) for locations and contents.

## Your choices and contact

You can manage or delete your projects, media, logs and other local application data using your operating system. Deleting a project does not necessarily delete linked media or retained voice recordings. You can avoid the online features above and disable configured show networking; opening About initiates an update check, and so does starting Xhape while "Check for updates automatically" is on.

For privacy questions, contact the project through its [GitHub repository](https://github.com/Blad3Mak3r/xhape). GitHub issues are public, so do not include sensitive information in an issue.
