# Video and projection mapping

Xhape plays video clips on the timeline, locked to the same clock as the timecode, and sends the picture to one or more
displays or projectors. Each output can be cut into slices, bent to fit the surface it lands on, blended with the
projector next to it and masked. This guide covers the whole path, from importing a file to lining up the projectors on
stage. How the decoding works and what building Xhape needs is in [Video decoding](video.md).

## Clips on the timeline

![The Edit view playing a show with an audio track, a video track with an opacity curve over its thumbnails and a volume curve over its sound, notes, MIDI, OSC and DMX](./screenshots/edit-1440.jpg)

**File > Import > Video** adds a file on a new video track of the active timeline, with a clip at the playhead. Xhape
reads MP4, M4V, MOV, WebM, MKV and AVI (VP8, VP9 or AV1 in WebM). What plays depends on the codec inside the file. A file it cannot read is refused with the reason. Transparency is kept:
a WebM with alpha, or a MOV in ProRes 4444, HAP Alpha or QuickTime Animation, shows the tracks below where it is
transparent, and black where nothing is below. The file is **not** copied into the project: the show refers to it by
path, so a video of several GB never bloats the `.xhape` (see [Media and offline files](#media-and-offline-files)).

A video clip is edited like an audio clip: drag it to move it, drag its edges to trim it, split it at the playhead and
delete it. It shows thumbnails of the picture and, under them, the waveform of its sound and the tempo found in it.

The sound of the video plays with the clip. The video track has a fader, a meter and an output in the routing, like an
audio track: pulling the fader down silences the sound and keeps the picture, and muting the track takes both away.

**Fit** in the clip's inspector chooses how its picture is sized into the composition (see [Composition](#composition)):

- **Fit** shows the whole picture as large as it goes, keeping its shape, with black bars where it does not reach.
- **Fill** covers the whole composition, keeping its shape and cropping what reaches past it.
- **Stretch** takes exactly the composition, changing the picture's shape if it has to.
- **No fit** keeps the video at its own size in pixels, centred: smaller than the composition leaves black around it,
  larger is cropped.

The picture follows the transport frame by frame. It is black while stopped, before a clip and after it. When two video
tracks overlap, the upper track covers the lower one wherever its picture is; around a clip that does not fill the
composition, the track below shows.

If drawing a screen fails during a show, Xhape opens that output again by itself. The other screens go on.

### Texts and effects

A video track also holds [texts](timeline-editing.md#text), over the videos and with their own entrance and exit, and any
of its clips can have [effects](timeline-editing.md#effects-on-a-clip).

### Opacity and volume curves

Select a video clip and double-click its picture to add a point of its opacity, or the sound under it to add a point of
its volume; drag the points to draw the curve. Where the picture is not at 100%, what is below it shows through, or
black. See [Volume and opacity curves](timeline-editing.md#volume-and-opacity-curves).

### Fades

A fade is part of the opacity curve: with the clip selected, drag the ring at the left end of its line in for a fade in,
the one at the right end for a fade out. A clip fades in from black, or from whatever the tracks below show, and fades
out the same way, and its sound fades with it. See [Fades](timeline-editing.md#fades). Two clips that
overlap on one track [cross-fade](timeline-editing.md#crossfades) by themselves. On two tracks, fade in the upper one: while it
fades, the clip under it shows through.

## Composition

The **composition** is the picture every clip is sized into and every slice is cut from. It is the size of the
project's first video until **Preferences > Outputs > Video > Composition** sets one of its own, for example 3840 × 1080
for two 1920 × 1080 projectors side by side: each clip is then fitted, filled or stretched into it as its **Fit** says.
**Use the video's size** goes back to the first video's size. The composition belongs to the project.

## Screens

Video outputs are set up in **Preferences > Outputs > Video**. Each **screen** is one output: a window on a display of
its own, with its own slices and masks. Every project has one screen; **Add screen** adds more, up to eight, for example
one per projector. The tabs at the top choose the screen being edited, and the dot on a tab is lit while its window is
open. The **Output to this screen** switch turns a screen off without closing it: its window stays where it is and shows black, until the switch is turned back on. A screen can be renamed (its window title follows) and removed, except the first one.

**Display** chooses where the screen opens. **Off** closes it. **Window mode** can be **Automatic**, **Full screen**
or **Windowed**. In automatic mode, the output opens in a window on Xhape’s display and fills another display.

The display assignments, window modes, slices and masks are saved with the project. Xhape opens video windows only for
the open project, and only on its assigned displays. A new project or an older project with no saved assignments starts
with its outputs closed. If a saved display is disconnected, its window opens when the display becomes available or
you choose another one. All screens share the decoded video.

For shows with video clips, Show check warns when every screen is off and reports an error when an enabled screen’s
saved display is disconnected.

## Sending a screen through NDI

Choose **NDI (network)** as the **Display** of a screen to send it over the network instead of opening a window. It works
in CUE and VJ shows. Other programs and computers find it as `COMPUTER (Xhape - <screen name>)`, for example a video
mixer, a streaming program or another Xhape.

- Sending needs the free **NDI runtime** on this computer. **Preferences > Application > NDI** says whether it is installed and
  has a button to download it; start Xhape again after installing it.
- The picture is what a window of that screen would show, with its slices, soft edges, masks and test card. Its size is the
  composition's, and its rate the project's, or twice the project's when that is 30 fps or less. Turn on
  **Transparent background** to send it clear where nothing is drawn, instead of black, and lay it over another picture
  in the program that receives it. A soft edge or a mask then fades to clear.
- To send a clean copy while projecting, add a second screen and send that one: screens are independent, and up to eight
  of them can be windows or NDI in any mix.
- The sound of the main audio output goes with every screen sent, while the audio output runs.
- While the transport runs, every picture and its sound carry the show's timecode, as the time of day it reads. The rest
  of the time NDI counts one of its own.
- The screen's status says how many receivers it has and whether one has it in preview or on air.
- NDI needs a wired gigabit network: a 1080p60 screen takes about 150 Mbit/s for each receiver. If nothing appears on the
  other computer, let Xhape through the firewall.

NDI® is a registered trademark of Vizrt NDI AB. See [ndi.video](https://ndi.video/).

## Sharing a screen through Spout

On **Windows**, choose **Spout (this computer)** as the **Display** of a screen to share it with the other programs of the
computer instead of opening a window. There is nothing to install. The others find it as `Xhape - <screen name>`, for
example TouchDesigner, OBS with its Spout plugin or another Xhape. If a program already sends that name, `_1` follows it.

- The picture, its size and its rate are those of a screen [sent through NDI](#sending-a-screen-through-ndi). It can
  have a **Transparent background** too. Sound and timecode do not go with it.
- The other program must draw on the same graphics card as Xhape's: on a laptop with two, choose the same one for both in
  the graphics settings of Windows.
- The picture stays on that card, with no copy to memory. It goes through memory, which costs more in 4K, while
  **Preferences > Application > Graphics > Keep decoded video on the GPU** is off or Xhape draws on another card than the one Spout uses.
- Spout only exists on Windows. A show that uses it opens on other systems with that screen closed.

## Reusing a video output

Use **Export video output…** in **Preferences > Outputs > Video** or the VJ **Output** menu to save an
`.xhapeoutput` preset. It contains the composition size and the screens with their display assignments, window modes,
slices, masks, LED fixtures and test-card settings. Use **Import video output…** in another project to replace its video output in one
undoable step. A test-card logo is stored as a reference to a project image. If the target project lacks that image,
choose a logo there after importing. Check the saved display assignments when moving the preset to a different rig.

The **Advanced Output** window has the same preset in its second bar: **Preset > Save…** and **Load…**.

## Slices as SVG

In the Advanced Output, **Slices as SVG > Export…** draws the slices of the selected screen in an `.svg` file, so you can
edit them in a vector editor, and **Import…** replaces the slices of that screen with the shapes of an SVG file, in one
undoable step.

The drawing has the size of the composition and two groups, named after the slice (a repeated name gets a number):

- the group `output` holds a polygon per slice: its four corners on the screen, or the outline of its
  [shape](#shapes);
- the group `input` holds a rectangle per slice, or the outline of its shape: the part of the composition it cuts.

On import, each shape of four vertices places a slice by its corners (top left, top right, bottom right, bottom left,
whatever order they are drawn in), and any other shape with 3 to 64 vertices becomes a slice of that
[shape](#shapes), with straight lines between its vertices. One with more is placed by the box around it. A shape in the group
`input` with the same id as an `output` one chooses the part of the picture it cuts, vertex by vertex when both have the
same number of them; with no such shape, or with shapes outside both groups, the slice cuts the whole composition. Rectangles and polygons keep their transforms. A drawing has at
most 64 shapes. Soft edges, test cards and sources are not in the file: imported slices start with the defaults.

## Slices

![The mapping editor: a slice of the picture on the left, placed on the screen on the right, and a mask](./screenshots/mapping-1560.jpg)

With no slices, the whole composition is fitted to the screen, keeping its shape. **Add slice** cuts the picture into parts
and places each one where it goes, as the advanced output of a media server does:

- **Picture** (left) is the video. Drag the slice to choose which part of it the slice shows, and its corner to resize it.
- **Screen** (right) is the output. Drag each of the four corners to place the slice; moving one corner on its own leans
  the slice to fit a surface seen at an angle, and dragging inside the shape moves it whole.

Each stage shows its size in pixels: the picture in the size of the composition, the screen in the size of the chosen
display. Below the stages, the selected slice's rectangle (**X**, **Y**, **Width**,
**Height**) and its corners can be typed in those pixels instead of dragged.

A slice cuts the whole composition by default. In a VJ project, its **Source** menu in the properties can instead pick
one **layer** or one **group** of the grid, and the slice then shows that alone: the layer's clips with its own effects,
opacity and blend, or the layers of the group mixed as the group is. A layer or group source is taken before the
composition's effects (feedback, trails, bloom and the composition's effect stack), which do not apply to it. Several
slices can cut the same source, and the screen monitor of the editor shows each slice's own source. A slice whose layer
or group is bypassed or held back by a solo shows nothing; one whose layer or group has been deleted goes back to the
composition. Its rectangle (**Input**) is a part of the source picture, which is the size of the composition.

A slice can be renamed, hidden without losing its place, or have its corners put back where its rectangle is
(**Reset corners**). **Remove all slices** goes back to the whole picture. Every drag and typed value is one undo step.
Advanced Output has its own undo history: its **Undo** and **Redo** buttons and shortcuts step through the changes made in that window,
and undo in the main window leaves them alone.

The mapping is kept in fractions of the picture and the screen, so it keeps its shape when the show moves to a display
with another resolution.

## Shapes

A slice does not have to have four corners. In the properties of a slice, **Shape** cuts it as a **Triangle**, **Pentagon**,
**Circle**, ellipse, diamond, hexagon, octagon or star, in the middle of the part it has. **Rectangle** makes it a
plain slice again, and **Square** a plain slice as wide as it is high. All but the rectangle and the ellipse start as wide as they are high. The list
shows the shape a slice has, and **Free form** once a point of it moves apart from the others. From there the shape is yours:

- Drag a point to move it, on both stages. In **Input selection** it changes what is cut out of the picture; in
  **Output transformation** it changes where that lands, and the picture bends with it. Line the points up with the object
  on the output, and cut the picture as you like on the input.
- Double-click a line to add a point there, and press Delete to remove the selected points. A right click on a line or on a
  point offers the same, and the curve of the point. **Add point** in the properties puts one after the selected point. A
  shape has 3 to 64 points. Adding a point to a plain slice makes a shape of its four corners. A slice with a mesh keeps
  the points of its mesh. The points of a mask are added and removed in the same ways.
- **Curved lines** joins the points with a curve instead of straight lines. With points selected, the switch is of those
  alone: the lines curve through them and the other points stay corners. A point added to a curved line is curved too, and the line keeps its course until you move the point. To bend one side, add a point to it, turn its
  curve on and drag it. Curved points are drawn round.
- Shift adds points to the selection, and what is picked moves, scales and turns together. The place of the selected
  points on the screen can also be typed.

The [Outline](vj-generators.md#outline-outline) and [Chaser](vj-generators.md#chaser-chaser) generators follow the shape,
so a line that runs round a slice runs round the object it is projected on. It starts at the first point, which is drawn
filled.

The edges of a slice that run at a slant or on a curve are smoothed on the outputs, with a shape or without one. Two slices
that share a slanted side leave no line between them.

A shape has no mesh: choosing one takes the mesh away. The soft edge fades towards the sides of the box around the shape,
and **Blend overlaps** leaves it out. LEDs and the test card use that whole box, and the card is then cut by the shape.

## Mesh

Four corners fit a flat surface. For a curved or uneven one (a column, a dome, a cloth, a set piece), give the slice a
**Mesh** in its properties: choose how many **Columns** and **Rows** it is divided into, up to 8 each, and the slice shows
a point at every crossing in **Output transformation**. The picture stays where it was until a point is moved.

- Drag a point to bend the slice around it. Shift adds points to the selection, and what is picked moves, scales and
  turns together. Snapping works as with the corners.
- **Curved** bends the slice in curves through the points instead of straight lines between them.
- Changing the columns or rows keeps the slice as it is and places the new points on it, so start with few and add more
  where they are missing. 1 by 1 takes the mesh away and leaves the four corners.
- The outer corners of the mesh are the slice's corners. **Reset corners** flattens the mesh too, and linked corners do
  not apply to a slice with a mesh.

The soft edge follows the bent sides, and the screen monitor shows the slice bent as the output does. The slices
exported to SVG carry their four corners only.

## Test pattern

![The test pattern on two projector screens: grid, circles, colour bars, coloured corners, each slice named with its size, the picture size, the time and the white sweep](./screenshots/pattern-1440.jpg)

**Test pattern** shows a test card on every screen wherever there is no picture, to line the slices up on the real
surface. Each slice has a card of its own, drawn in the slice's pixels: a checker of cabinets in the slice's colour with a
grid you set to the size of the LED cabinets (128 x 128 by default), cabinet ids, a circle and diagonals, the slice's name
and resolution, colour bars and a moving clock and frame counter. Its settings are in **Advanced Output > the slice > Test
card**; see [The test card](./vj-mode.md#the-test-card) for all of them.

Turn it off before the show: it is only drawn where no clip is showing, but it is meant for setting up.

## Soft edge

![Two projector outputs side by side, each fading out where they overlap, the left one with a mask](./screenshots/outputs-1440.jpg)

When two projectors overlap to make one wider picture, the overlap is twice as bright. **Soft edge** fades a slice to
black over a percentage of its width or height from each side (**Left**, **Right**, **Top**, **Bottom**), so the two
pictures blend into one:

1. Give both slices the same part of the picture in the overlap, so they show the same image there.
2. Press **Blend overlaps**: every slice, on all the screens, fades over exactly the part of the picture it shares with
   its neighbour. Press it again after changing what a slice shows. To set a side by hand, type the overlap's share of the
   slice: right on the left projector, left on the right one.
3. Adjust **Curve** until the overlap is as bright as the rest. 1 dims the light evenly; higher keeps it brighter for
   longer, lower makes it darker sooner. Most projectors land between 1.5 and 2.5.

**Blend overlaps** takes the visible slices of the enabled screens that cut the same source and are not turned. Two are
neighbours when they face each other over at least half of their side; a side with no neighbour keeps the fade it has.

## Pixel mapping: LEDs over DMX

A slice can light LED strips, pixel bars or panels too. Turn on **Send to LEDs** in its properties: its part of the
picture is divided into a grid of cells, and each cell's mean colour goes to a pixel over **Art-Net** or **sACN (E1.31)**.

| Field | What it does |
| --- | --- |
| **Fixture** | One of the show's [fixtures](#led-fixtures), which then says the pixels, wiring, colours and gamma, or none, to set them here. |
| **Pixels across**, **Pixels down** | The grid: a strip of 60 is 60 by 1. Up to 512 each way and 8192 in all. |
| **Wiring** | How the line of pixels runs: row after row or column after column, each from the same side or there and back. |
| **First pixel** | The corner of the slice the line starts in. |
| **Colour order** | The order of the channels of a pixel, 3 of them, more with a white lamp (**RGBW**, which takes the light the three colours share), an amber one (**RGBA**) or both (**RGBWA**), and one for **White** alone, which shows the brightness of the picture. |
| **Protocol**, **Host** | The receiver: the address or name of a node, or a broadcast address. Nothing is sent while the host is empty. With several networks, choose which one it leaves by in [Preferences > Outputs > DMX](dmx-lighting.md#choose-the-network-interface). |
| **Universe**, **First channel** | Where the fixture starts. Universes count from 0, as Art-Net numbers them (sACN sends the same number plus one); channels from 1. |
| **Level** | How bright the LEDs are, of the picture. |
| **Gamma** | From 1 to 3. LEDs often look washed out next to the picture, as they take their values as light: 2.2 darkens the middle tones to match it. Leave it at 1, which sends the colours as they are, when the controller has a gamma of its own. |

In **Input selection** the Advanced Output draws every LED over the slice as a square, in the space of the picture it takes its
colour from and in the colour it is sent, with the level and the gamma applied. It needs no receiver, so a rig can be laid out
before it is wired. The LEDs switch, beside the grid and snap ones, hides them to see the picture under them; it is there when
a slice of the screen is sent to LEDs. While a slice is dragged its LEDs are hidden until it is let go.

**Ends at** shows the last universe and channel the slice takes. A pixel is never split between two universes: when it does
not fit in what is left of one, it starts the next, so a universe holds 170 pixels of three channels or 128 of four.

The LEDs follow the slice: its rectangle and its turn choose the part of the picture, its **Source** can be one layer or
group, and hiding it, or turning its screen off, puts them out, as **Output > Disable output** does. The output window does
not have to be open: for LEDs alone, add a screen, leave its **Display** off and put the slices there. Where the slice goes on
the screen, its mesh, soft edge and masks are the projector's and do not change the LEDs.

Colours are sent up to 40 times a second, only when they change, and repeated once a second so a node that lost them
recovers. They are measured on the small picture the monitors draw (480 pixels wide), which is plenty for a cell but not
for more than that many pixels across the composition. Slices that share a channel merge: the highest value wins, and **Shares channels with** names the other slices that send
to the same ones, as that is seldom meant. The [DMX tracks](dmx-lighting.md)
of a cue show do not merge with them: give each its own universes.

### LED fixtures

A fixture is the description of a panel, a bar or a strip: its pixels, how they are wired, the order of its colours, its
gamma and the channels around the pixels. It is made once and used by as many slices as there are of it in the rig, each with
its own host, universe and channel. Editing it changes every slice that uses it.

Fixtures are edited in the **LED fixtures** stage of the Advanced Output, with a list of them in the place of the screens. The
middle draws the grid of pixels with the wire that runs through them, from the lit square, and the number of each pixel when
there is room for it. **+ Fixture** adds one, and **Make a fixture of this**, in the LED properties of a slice, makes one of
what the slice has and links the slice to it.

| Field | What it does |
| --- | --- |
| **Channels** | The channels in the order the fixture takes them. **Add a fixed channel** puts one **Before the pixels** or **After the pixels**, up to 32 each: it is always sent the same value, with or without a picture, as a dimmer that has to be open at 255 or a mode channel. Its menu moves it, past the pixels too, and removes it. |
| **Channels in all** | What to leave between two of them. |
| **Slices that use it** | How many follow it. **Remove from the show** leaves them with the shape it had as their own. |

The stage has its own undo history: there, **Undo** and **Redo** and their shortcuts step through the changes to the fixtures and leave the
slices and screens where they are, and in the other two stages they never touch a fixture. A slice whose fixture is undone or
removed keeps its shape, and uses the fixture again when it comes back. The fixtures kept on this computer are no part of it.

**Keep on this computer** saves the fixture for other shows, in the place of the one of the same name; the list at the end of
the properties adds a kept one to the show or deletes it. A show carries its own fixtures, and an output preset those its
slices use, so neither needs the ones on the computer.

## Masks

A mask blacks out a shape on one screen, over every slice: a door, a speaker stack, a part of the set the projector
should not light. **Add mask** puts a square on the screen stage:

- Drag its points to shape it, or drag inside it to move it whole.
- **Add point** puts a new point after the selected one; **Remove point** takes the selected one away, down to three.
- **Shape** redraws the mask as a ready-made one inside the box around its points: rectangle, square, circle, ellipse, triangle, diamond, pentagon, hexagon, octagon or star. Then drag its points to adjust it.
- **Fill the screen** (in the mask's menu) stretches the mask's box to the whole screen, so an ellipse touches the four sides. A **Circle** is measured in the screen's pixels, so it is round on any screen: it is the widest one that fits the mask's box, centred in it. Choose **Fill the screen** and then **Circle** for the largest circle the screen holds. A circle or an ellipse is just four points drawn as a smooth curve, so it is as easy to reshape as a rectangle: drag a point and the curve follows.
- **Smooth** draws a curve through the mask's points instead of straight lines, for any mask. Turn it off to get corners again.
- **Invert** blacks out everything but the shape, to keep the picture inside it.
- **Hide** turns the mask off without losing it. **Delete mask** removes it.

A screen has up to 8 masks of up to 64 points. Older projects keep their circles as many-point polygons.

## Converting to HAP

Large files and shows with several layers play best in **HAP**, the codec media servers use: every frame stands on
its own, so jumping anywhere in the clip is instant. Select a video clip and press **Convert to HAP** in the inspector;
it shows how far it has got and can be cancelled. The copy (`<name> (HAP).mov`, beside the original file) keeps the
same frames, rate and sound, and HAP Alpha keeps the transparency of a transparent clip. When it is done, every clip of
that video uses the copy, with its place, trim, fit and fades unchanged; **Undo** goes back to the original. HAP files
are much larger than H.264, so they take more room on disk. The copy is written beside the original and linked; if that
folder cannot be written, the conversion says so instead of putting the copy somewhere else.

## Media and offline files

Audio, videos and images are **linked, not stored**: importing a file adds a reference to where it is, like a media
server does, and the `.xhape` stays small. Moving the show to another computer therefore needs its media too, which is what
**Collect media** is for. Images include SVG files, which are drawn as vectors at the size they are shown (see
[SVG](./video.md#svg)).

- **File > Media…** lists every file of the project (name, kind, state, file and how many clips use it). The status bar
  shows a vermilion **N offline** button whenever a file is missing; opening a project never stops for one and never asks.
- An **offline** file shows on the timeline and in the grid with its name over a dim striped background and an
  **Offline** label. It plays nothing (black, silence) and the rest of the show keeps working. The inspector shows its
  path and a **Relink…** button.
- **Relink…** (on a row, or in the inspector) picks the file that replaces a missing one, which must be the same kind of
  media. Every other missing file whose name is in the same folder is relinked with it.
- **Search folder…** looks in a folder, and the folders under it, for every missing file by name (not case sensitive)
  and relinks what it finds. It says how many are still missing. Relinking is one step of **Undo**.
- **Collect media…** (the project must be saved) copies every file into a folder called `<project name> Media` next to the
  project file, takes the media of an older project out of the `.xhape`, and links them there. A progress bar shows the
  copy of big files. Save afterwards to keep it. The folder and the `.xhape` then move together: the project also
  stores each path relative to its own file, so it finds its media again after being moved.
- Projects from earlier versions keep their media inside the `.xhape` and open as before ("In project" in the list).
  Collect media turns them into linked files. Speech made by the voice operator always stays inside the project.

## Decoding on the graphics card

Xhape decodes H.264, HEVC, VP9 and AV1 clips on the graphics card when the computer has a decoder for them (Direct3D 12 or 11
on Windows, VideoToolbox on macOS, VA-API or NVIDIA on Linux), which leaves the processor free and plays large
files smoothly. When the card cannot take a file, it is decoded on the processor instead, without a break.
So are videos less than 144 pixels wide or high, which cards do not take.
On Windows, AV1 files with film grain use Direct3D 11, which adds the grain.
**Preferences > Outputs > Video** says which one is in use while a clip is open.

## Running the show

Choose each screen's display before the show and run Show check. The windows open with the project and show the
timeline playing in the transport or setlist. If you close an output window by hand, set **Display** to **Off** and
select the display again to reopen it.

While a screen is open or sent through NDI or Spout, in CUE and in VJ, Xhape keeps the computer's displays on and the
computer awake, so neither the screen saver nor the power settings interrupt the show. They work as usual again when
the last output closes. Putting the computer to sleep by hand, or closing the lid of a laptop, still does what the
system is set to do. On Linux the desktop has to offer it, as GNOME, Cinnamon, MATE, KDE and Xfce do; the log says so
when it cannot.
