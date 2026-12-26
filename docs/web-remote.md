# Web remote

Phones, tablets and other computers on the network of the show can follow it, or help to run it, in their browser. There
is nothing to install on them, though a phone or a tablet can have it [as an app](#as-an-app). Xhape stays the **master
clock**: this moves it, as a MIDI controller or OSC do (see [Remote control](remote-control.md)).

It is **off** until you turn it on, and no device sees anything of the show until you let it in.

## Turn it on

1. Open **Preferences > Remote control > Web remote** and turn on **Let other devices connect**. If the system asks whether Xhape may
   use the network, allow it on private networks.
2. On the other device, scan the QR code or type the address beside it, such as `http://xhape-1a2b.local:8090`. The
   device has to be on the same network as this computer. That name stays the same when the address of the computer changes.
   If the device does not find it, type the second one, such as `http://192.168.1.10:8090`.

The port is **8090** until you choose another. With more than one network in the computer, **Network** limits the web
remote to one of them, for example the one of the show and not the one of the internet.

The choices and the devices belong to the computer, not to the project.

## Let a device in

1. The device asks for a name ("Ana's iPad") and shows a code of four digits.
2. The status bar of Xhape turns amber: a device waits. Press it, or open **Preferences > Remote control > Web remote**.
3. Check that the code is the same, and choose a role in **Let in as…**. **Refuse** sends it away.

The browser of the device remembers it with a cookie, so the next time it comes in by itself with the role it had.

Once a device is in, the top of its page shows the version of the Xhape it is connected to.

## Roles

A device has one role for CUE shows and another for VJ shows, and the list shows those of the kind of show that is
open. A change applies at once.

| Role | What it can do |
| --- | --- |
| No access | Nothing, and it sees nothing of the show. Every device starts like this in the mode it was not let into. |
| CUE · Viewer | Follow the show: clock, running order, cues, countdowns and notes. |
| CUE · Operator | The same, and GO, leaving a loop, play, pause, stop and going to a cue. |
| VJ · Camera | Send its camera, and nothing else: it sees nothing of the show. |
| VJ · Viewer | Follow the grid: what plays, what waits and the faders. |
| VJ · Launcher | The same, and launch clips and columns, stop layers and groups and change the deck. |
| VJ · Operator | The same, and the master, video, audio and transition faders of each layer, the master and video of each group, the composition master and blackout, the knobs of the dashboards and the tempo. |

Every VJ role but No access can also [send its camera](#a-device-as-a-camera).

No role can edit the project or manage devices: that is done in Xhape.

## The CUE page

With a setlist prepared in Live, the page shows the clock, what plays with the time it has left, the cue on standby with
its countdown, the notes, the running order and the list of cues, which follows the show. With nothing prepared, also on
the timeline, it says that the show is not ready yet, and changes by itself when it is.

For an operator, **GO** says what it will do. **Stop** has to be held, so that it does not happen by accident, and going
to a cue takes two taps: the cue, and then **Go to this cue**.

## The VJ page

The grid of the deck, with the still picture and the name of each clip, the layers and the columns. A tap launches a
clip; a clip whose trigger is **Piano** plays while the finger is on it. No video is sent to this page: the pictures are
the ones of the grid of Xhape and do not move.

A [group](vj-mode.md#groups) has a row over its layers, with a key that stops all of them and a key for each column, which
launches that column on the group only. A tap on its name folds it, on that device alone; at first it is as in Xhape.

Each layer has its master, video, audio and transition faders, and each group its master and video. A fader moves as much
as the finger does, so touching it does not make the level jump. What is moved here is moved in Xhape, and can be undone
there.

**Dashboard** has the knobs of the [dashboards](vj-mode.md#dashboard) that move something: those of the composition, of each
layer and of the clips that are playing. A knob moves like a fader. One with a modulation says **Modulated** and turns by
itself, so it cannot be moved from here. The knobs are named and linked in Xhape.

**Tempo** has the keys of [the BPM bar](vj-mode.md#the-bpm-bar): the tempo, which can be typed, **−** and **+**, **Tap**, **÷2** and
**×2**, the two arrows that run the beats slower or faster while they are held, **Resync** and **Pause**. The taps are timed on
the device, so a slow Wi-Fi does not change the tempo they give. The beat lights arrive through the network a little after the
beat: they show that the beats run, and are not for playing along to. An arrow held on a device that loses its connection is let
go. In an [Ableton Link](vj-mode.md#ableton-link) session **Resync** is off, because the bar is the session's.

On a phone the clips, the faders, the dashboard and the tempo are four tabs. On a tablet or a computer the tempo is a bar under
the grid, and the faders and the dashboard take turns beside it.

## As an app

A phone or a tablet can keep the web remote as an app: with its own icon, without the bars of the browser, and with the
screen on while it follows a show. It also opens when Xhape cannot be reached: it says **Looking for Xhape…** and goes on
by itself when it finds it. Nothing of the show is kept in the device, so without Xhape there is nothing to see or to press.

Press **Install Xhape on this device** where the page asks for the name, or the arrow at the top once the device is in.
The page guides you through two steps:

1. **Trust this Xhape.** The device needs the [certificate](#the-certificate) of this computer. Come back to the page when
   it is installed: it finds out by itself, and **Go on** appears. If it does not, close the browser and open the page again.
2. **Add it.** On an iPhone or iPad, **Share > Add to Home Screen** in Safari. On Android, **Install** on the page, or
   **Add to Home screen** in the menu of Chrome.

Open it from its icon and let it in once more: for the browser the app is another place, so it does not have the cookie
of the page. The device appears twice in the list; **Log out** the old one.

- The app looks for this computer by a name of its own, such as `xhape-1a2b.local`, so it still works when the address
  of the computer changes. iPhone and iPad find such names, and Android does from version 12. Where the name is not
  found, the guide uses the address and says so: if it changes, the app has to be installed again. The same happens if
  you choose another port.
- Each computer with Xhape is a different app, with its own certificate.
- When Xhape is updated, the app takes the new pages the next time it connects.
- Chrome may need the internet at the moment of installing on Android. It is not needed afterwards.

Without the certificate, the page can still be added to the home screen, but it does not open without Xhape.

## A device as a camera

A device with a VJ role can be a camera of the show, like an NDI camera but with nothing to install.

1. On the device, press **Camera** at the top of the page. With the role **Camera** the page is only that.
2. The page says that a warning comes next. Press **Continue**, and in the warning of the browser choose to visit the page:
   **Advanced > Proceed** in Chrome, **Show Details > visit this website** in Safari.
3. Allow the browser to use the camera, and the page shows what it sees. Press the round button to send it: the button
   turns red and the page says **Sending to Xhape**.
4. In Xhape, drag **Live input** from **Generators** onto a cell and choose `Web · name` in **Device**. Press **↻** if it is
   not in the list yet. See [Live input](vj-generators.md#phones-and-other-devices-as-cameras).

The button with two arrows changes between the front and the back one. The page has to stay open, in front and with the screen on:
phones stop the camera of a page that is not seen. Where the browser lets it, the page keeps the screen on by itself. When
the connection is lost it tries again until you press the round button once more. There is no sound.

The page shows all of the picture that Xhape gets, with the keys on bands one sees through. At the top are its lines, how
long it has been sending and its pictures a second. The key with the symbol of Xhape goes back to the other pages.

While it sends, a small graph in a corner shows the **ping**: the time a packet takes to go to Xhape and come back, now and
in the last minute. It tells how good the Wi-Fi is. A steady line under 20 ms is a good network; peaks mean that the picture
arrives in jerks, and from 100 ms on it turns amber. It is not the whole delay of the picture, which also has that of the camera.

- **Zoom:** spread or close two fingers anywhere on the screen. The keys 0.5, 1, 2, 4 and 8 jump to a zoom, and a finger that
  slides along them moves through what is between. Each camera has its own range. Without zoom, use the **Scale** of the clip
  in Xhape, which enlarges the picture it receives.
- **Focus on a point:** touch the picture. The camera keeps focusing there until you press **AF** or change the zoom.
- **Focus by hand:** press **AF**, which turns to **MF**, and move the slider between **Near** and **Far**, to blur the
  picture and bring it back. Press **MF** for the automatic focus.
- **Light:** the key with the bolt turns the light of the phone on, where the camera has one.
- **Pictures a second:** touch the number at the top to change between 60 and 30. At 60 each picture arrives sooner; at 30
  the camera takes in up to twice the light, for a dark place. Without a line under it, the camera has one rate only.

What can be moved depends on the browser and on the phone:

| | Zoom and light | Focus |
| --- | --- | --- |
| Safari on iPhone and iPad (17 or later) | yes | no: it always focuses by itself |
| Chrome on Android | yes | on a point, and by hand where the phone allows it |

Every browser of an iPhone is Safari underneath, so none of them can move the focus. To take a picture out of focus from there, put
the [Blur](vj-effects.md#blur-blur) effect on the clip.

Plug the phone in for a long show, and use a 5 GHz Wi-Fi near the stage: the picture takes up to 14 Mb/s for each device.

### Sending the screen

Where the browser can share the screen, the page has two keys at the bottom, **Camera** and **Screen**. Press **Screen**,
choose what to share in the window of the system, press the round button and open what you want to show. While it is
sending, one press goes from the camera to the screen and back, in the same clip. Sharing ends with **Camera**, or with the key of
the system or the browser that stops it, which also stops sending. It has no sound.

| | Can send its screen |
| --- | --- |
| Chrome, Edge, Firefox and Safari on a computer | yes: a tab, a window or the whole screen |
| Safari on iPhone and iPad | with iOS 27 or later |
| Browsers on Android | no: none of them can |

From Android, use an app that sends the screen as an NDI source, and choose it in the same **Live input**: see
[NDI sources](vj-generators.md#ndi-sources). Any phone also works through an HDMI adapter and a capture card.

On an iPhone, make a test with the app you want to show before the event: the system decides whether a page goes on while
another app is in front.

### The delay

Xhape shows the newest picture as soon as it is decoded, and keeps none waiting. What is left depends on the camera of the
phone and on the Wi-Fi. To keep it low:

- Connect the computer to the router with a cable, and only the phone through Wi-Fi, at 5 or 6 GHz.
- Leave the camera at 60 pictures a second.
- Avoid the hotspot of a phone, and networks that the audience uses.

### The certificate

Browsers give the camera only to a page with an encrypted connection (HTTPS), and nobody gives certificates to a computer
of a local network. So Xhape makes its own, and the browser warns because it does not know who made it. The same port
answers both `http://` and `https://`.

To have no warning, install the certificate of Xhape on the device. The page of [the app](#as-an-app) guides you, or
download it from `/certificate.crt` at the address of Xhape. Do it on a network you trust.

- **iPhone and iPad:** in Safari, allow the download, then install it in **Settings > General > VPN & Device
  Management**, and turn it on in **Settings > General > About > Certificate Trust Settings**.
- **Android:** in **Settings**, look for **CA certificate**, press **Install anyway** and choose the file. It works for
  Chrome; Firefox does not use it. Android may say from then on that the network can be monitored: it says so of any
  certificate that its owner installs.

Each computer has a certificate of its own. It is only good for addresses of local networks and for the name of that
computer, never for a site of the internet. Its private key stays in `web-keys.json`, in the app data folder, and never
leaves this computer. Deleting that file with Xhape closed makes a new one, and the devices have to trust it again. The
certificates of Xhape 0.12.1 and earlier did not have the name of the computer, so the first start of a later version
replaces them once: install the new one on the devices that had it.

## When the connection is lost

The page says **Disconnected** over everything and tries again by itself. The clips it was holding are let go. What is
pressed meanwhile is not kept.

Let the device keep its screen on: a phone that sleeps stops following the show until it wakes up. [The app](#as-an-app)
keeps it on by itself.

## The devices

Each device in the list has the name it gave, its system, whether it is a computer, a tablet or a phone, its IP address
and its MAC address. The system and the kind are what its browser says.

- **Log out** forgets the device. It can ask to join again.
- **Ban** puts it out and keeps it out until you press **Lift ban**.

The MAC address comes from this computer, which only knows it for the devices of its own network: behind a router it is
shown as `—`. Phones, tablets and some computers use a **private** address, one for each network, which can change after
some time or when their owner asks for it. A ban covers the device and its MAC address, so one that changes it can ask
again, but as a new device: it waits for you and sees nothing. For the same reason a device you know can have to wait
again when it moves from Wi-Fi to cable.

## Security

The connection of the pages of the show is not encrypted in the browser, because browsers warn about the certificate of
a computer on a local network. Somebody on the same network could read it. The app, the page of the camera and its
picture are encrypted. Use a network with a password, better one only for the show, and turn the web remote off when you
do not need it.

The names, addresses and roles of the devices are kept in `web.json`, in the app data folder of this computer. They are
never in a project, in the logs or in the diagnostics. Logging a device out deletes them.

## If a device cannot open the address

- Check that both are on the same network. The Wi-Fi for guests of many routers keeps its devices apart.
- On Windows, check that the firewall lets Xhape through on the network you use.
- If the camera page says **Connection lost** while the other pages work, the firewall may be stopping the picture: it
  comes through a UDP port of its own, which changes each time. Let the application through, not only the port.
- If Xhape says that the port could not be opened, another application has it: choose another one.
