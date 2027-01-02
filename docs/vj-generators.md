# VJ generators

A generator is a clip whose picture Xhape makes itself, with no video file: a solid colour, a strobe, a gradient, colour
bars, noise, a block of text, a countdown, a clock, the outlines of the output's slices, a chaser across them, the spectrum or the wave of the sound, particles that move with it, a live camera or a graph. Generators fill the composition, take part in the grid like any clip (launch, layer
blend, [effects](vj-effects.md), transport) and are stored with the project. See the [VJ mode guide](vj-mode.md) for the
grid and [VJ blend modes](vj-blend-modes.md) for how layers mix.

To use one, open the **Generators** tab of the media browser and drag a generator onto a cell of the grid. Select the
clip to edit its settings in the inspector. Each entry below is headed by the generator's name and its file name in
backticks, `like this`.

The picture of a generator, in its cell and in the browser, is what it really draws with its own settings, at one moment.
Those that follow the sound are drawn as with music playing, Outline and Chaser over four slices, and a strobe as a lamp
at its flash. Live input shows a drawing of a stage, because a camera is not opened until its clip needs it.

| Generator | Draws |
| --- | --- |
| [Solid Color](#solid-color-solid) | One colour over the whole composition. |
| [Strobe](#strobe-strobe) | Flashes of a colour. |
| [Gradient](#gradient-gradient) | A blend from one colour to another. |
| [Color Bars](#color-bars-bars) | The bars of a video test card. |
| [Noise](#noise-noise) | Random snow. |
| [Text Block](#text-block-text) | Lines of text over a clear background. |
| [Countdown](#countdown-countdown) | A clock that counts down to zero over a clear background. |
| [Clock](#clock-clock) | The time of day, the time since the launch or the show's timecode. |
| [Outline](#outline-outline) | The outline of the output's slices. |
| [Chaser](#chaser-chaser) | A beat-synced strobe that runs across the output's slices. |
| [Spectrum](#spectrum-spectrum) | How loud each pitch of the sound is, as bars, a line or a circle. |
| [Waveform](#waveform-waveform) | The wave of the sound, as a line or a circle. |
| [Particles](#particles-particles) | Particles that the sound pushes and makes grow. |
| [Live input](#live-input-liveinput) | A camera, a capture card, or an NDI or Spout source. |
| [Graph](#graph-graph) | The picture made by a generator graph. |

All colours are `#rrggbb`.

## Graph · `graph`

The **Graph generators** section of the Generators tab includes bundled presets and generator graphs saved in the
current project. Drag one into the grid, then launch the clip to run it through the same layer controls, effects and
blends as other sources.

| Preset | Picture | Default loop |
| --- | --- | --- |
| Line Weave | Fine, rotating cyan and pink lines on a transparent background | 16.5 s |
| Chromatic Drift | A field of two shifting gradients | 24 s |
| Radial Rings | Gold and rose rings flowing out from the centre | 8 s |
| Tilted Checkerboard | Peach and claret checks sliding diagonally | 12 s |
| Line Landscape | Teal contour lines drifting below a dusk horizon | 20 s |
| Crossing Waves | Intersecting blue and violet waves | 10 s |
| Spiral Bloom | Pink and lavender arms winding around a dark centre | 14 s |
| Pulse Tunnel | Jade ribs passing through a dark green tunnel | 9 s |
| Geometric Tiles | Repeating amber shapes rotating around mint centres | 16 s |
| Noise Field | Drifting fractal clouds of teal, orchid and coral that sway through the colour wheel | 20 s |
| Voronoi Cells | Cells of indigo and violet with glowing rose and gold borders | 12 s |
| Kaleido Bloom | Coral stars and mint gems folded into an eight-part mandala | 15 s |
| Glow Rings | Neon cyan and magenta rings flowing out from the centre, with a soft glow from a Bloom filter | 8 s |
| Feedback Tunnel | A turning star that flashes on the beat and flies out as a tunnel of its own echoes (a Feedback filter) | 20 s |
| Logo Rain | Copies of an image, such as a logo, falling at several depths, turning in 3D, over a transparent background (see [Logo Rain](#logo-rain)) | 20 s |
| 3D Logo | An image, such as a logo, as one thick piece that turns in the middle, hit and lit from its sides by the bass, over a transparent background (see [3D Logo](#_3d-logo)) | 20 s |
| Shader Plasma | A slow plasma of overlapping sine waves in shifting colours, written as one Shader node; its colour shift and scale are controls | 12 s |

In the graph editor, **New clip duration (s)** sets the starting duration of each clip you place from that generator
graph. New custom graphs and older graphs without a duration use 10 seconds. After placement, edit the clip's own
duration in the clip inspector. Changing the graph's default affects future placements.
The bundled graphs complete their animation at the default duration with a full clip region. To retime a copy's
animation, adjust the multipliers connected to Time in the graph and match the clip duration to the new cycle.

The Time node follows the clip's playback position, so a loop runs the animation from the start. Beat, Tempo and audio
nodes read the show clock and audio modulation. Graph pictures are rendered on the GPU. A clip whose project graph was
removed stays in its cell and is marked offline. Its picture returns when that graph is restored.

See the [Graph editor guide](vj-graph-editor.md) to copy presets, edit nodes and preview a graph.

### Logo Rain

Rains copies of one image. It is made for logos: a PNG with transparency or an SVG falls cut out over the layers below,
and an image without transparency falls as whole rectangles.

1. Drag **Logo Rain** from **Graph generators** to a cell and select the clip.
2. In the clip inspector, pick the **Image** among the media of the show, or press **Import image…** to add a file.
   Until then the clip shows nothing; its thumbnail uses Xhape's symbol to show the movement. A video works too, and
   plays in every copy.

Each clip keeps its own image, so two Logo Rain clips can show two logos.

| Control | What it does |
| --- | --- |
| Size | The size of the nearest copies, as a share of the output. |
| Density | How many copies there are, from none to a full sky. |
| Depth | How much smaller, slower and dimmer the far copies are. At 0 they are all alike. |
| Tilt | The most a copy is turned, in degrees, to either side. |
| Sway | How much the copies swing as they fall. |
| Turns X, Turns Y, Turns Z | How many times a copy turns round each axis in 20 seconds at normal speed, as it falls, seen in perspective. X tumbles it head over heels, Y turns it round its own upright axis, like a revolving door, and Z spins it flat, like a wheel. They add up. Each copy goes at its own pace, up to a third faster or slower, and either way round. As with a real piece, its back shows the image the other way round. At 0 it does not turn. |
| Rock X, Rock Y | How far the copies rock to either side of those axes, up to edge-on. With **Turns X** and **Turns Y** at 0 a logo only rocks, so it always shows its front and can be read. For Z, **Tilt** and **Sway** do this. |
| Thickness | How deep the copies are, as if the image were cut out of a plate: at the top, half as deep as the copy is high. |
| Light | A lamp above, to the left and in front, which shades the copies as they turn and flashes on them. At 0 the faces keep the image's own colours and only the rim is darker. |

With every **Turns** and **Rock**, **Thickness** and **Light** at 0 the copies are flat pictures. Moving **Turns** on air places
the copies anew, as each whole number is another movement. Thickness follows the transparency of the image, so an image
without transparency becomes a rectangular plate. It is also what costs the graphics card most: lower it first, then
**Density** and **Size**, if a 4K output with large copies falls behind.

The rain has no end and its clip has a transport of its own: see [Clips made of particles](#clips-made-of-particles). At normal
speed the nearest copies take about four seconds from top to bottom, the clip's **Speed** makes the rain faster or
slower, and its **Direction** makes the copies rise. To colour or light up the logos, add effects to the clip as usual.

To use the rain on something else, press **Edit a copy** in the Graph editor: the **Rain** node takes any image.

### 3D Logo

Shows one image as a single thick piece in the middle of the composition. It turns, jumps with the kick, and a lamp on
each side lights it with the bass. It is made for logos: a PNG with transparency or an SVG is cut out along its outline,
and an image without transparency becomes a rectangular plate. It does not open 3D models.

1. Drag **3D Logo** from **Graph generators** to a cell and select the clip.
2. In the clip inspector, pick the **Image** among the media of the show, or press **Import image…** to add a file.
   Until then the clip shows nothing; its thumbnail uses Xhape's symbol. A video works too.

Each clip keeps its own image.

| Control | What it does |
| --- | --- |
| Size | The size of the piece. At 1 the image fits the composition, as any other clip. |
| Turns X, Turns Y, Turns Z | How many whole turns it gives round each axis in 20 seconds at normal speed: head over heels, round its upright axis like a revolving door, and flat like a wheel. As with a real piece, its back shows the image the other way round. |
| Rock X, Rock Y | How far it rocks to either side of those axes, up to edge-on. With the **Turns** at 0 a logo only rocks, so it always shows its front and can be read. |
| Thickness | How deep the piece is: at the top, half as deep as the composition is high. At 0 it is a flat picture. |
| Punch | How much bigger a full blow of the bass makes it: at the top, half as big again. |
| Front light | How bright the image's own colours are without the lamps. At 0 only the lamps light it. |
| Side lights | How bright the two lamps are. |
| Follow the bass | How much of the light of the lamps waits for the bass. At 0 they are steady; at 1 they are off until it hits. |
| Left hue, Right hue | The colour of each lamp, in degrees round the colour wheel: 0 is red, 120 green and 240 blue. |
| Saturation | How strong those colours are. At 0 both lamps are white. |

The bass is that of [the sound the generators draw](#the-sound-they-draw), which is analysed while the clip is in the
grid. To follow the drums of another band, press **Edit a copy** in the Graph editor and connect **Mid**, **Treble** or
**Audio level** in place of **Bass**.

Its loop of 20 seconds has no jump. **Thickness** is what costs the graphics card most: lower it first, then **Size**, if
a 4K output falls behind. How detailed the logo is hardly counts, as the piece is not made of polygons.

## Solid Color · `solid`

One colour over the whole composition.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #ffffff | The colour. |

## Strobe · `strobe`

Flashes of a colour. Between flashes the layer shows nothing, so what is below shows through.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #ffffff | The flash colour. |
| Rate | 0.01 to 30 Hz | 8 Hz | Flashes a second. |
| Flash | 0.01 to 1 | 0.5 | How long each flash lasts, as a share of the time between two flashes. |

## Gradient · `gradient`

A blend from one colour to another across the composition.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| From | any colour | #000000 | The colour at the start. |
| To | any colour | #ffffff | The colour at the end. |
| Angle | -360 to 360° | 0° | Direction of the gradient. 0 is left to right, 90 is top to bottom. |

## Color Bars · `bars`

The seven bars of a video test card, left to right: white, yellow, cyan, green, magenta, red and blue. It has no
settings.

## Noise · `noise`

Random snow in one colour.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #ffffff | The colour of the snow. |
| Rate | 0.01 to 30 Hz | 30 Hz | New snow a second. |

## Text Block · `text`

Lines of text over a transparent background, so what is below shows through, as in Resolume's Text Block.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Text | up to 4000 characters | Text | The text. Enter starts a new line. It is applied when you leave the box or press Ctrl+Enter. |
| Font | any installed family | Inter | The font family. |
| Style | Regular, Bold, Italic, Bold Italic | Bold | The face of the family. |
| Size | 0.01 to 2 | 0.12 | Height of the font as a share of the composition's height. |
| Colour | any colour | #ffffff | The colour of the letters. |
| Opacity | 0 to 1 | 1 | How solid the text is. |
| Align | Left, Center, Right | Center | How the lines sit against each other. |
| Position X | -1 to 2 | 0.5 | Centre of the block, as a share of the composition's width. 0.5 is the middle. |
| Position Y | -1 to 2 | 0.5 | Centre of the block, as a share of the composition's height. |
| Rotation | -360 to 360° | 0° | Turn of the block, clockwise. |
| Spacing X (tracking) | -0.5 to 2 em | 0 | Extra space between letters. |
| Spacing Y (leading) | -0.5 to 2 em | 0 | Extra space between lines. |
| Lines | All, One | All | All shows every line. One shows one line at a time. |
| Line | 1st line onwards | first | With Lines on One, the line shown, or the one the advance starts from. |
| Advance | Off, 1, 2, 4, 8 or 16 beats | Off | With Lines on One, steps to the next line every so many beats of the grid's clock. Off is by hand. |

### Fonts and fallback

- The font and style pickers list what is installed on the machine.
- If the family or the face is missing on the machine that plays the show, the text is drawn in the bundled **Inter**
  (Regular and Bold, Latin), so a text always draws.
- A character the chosen face lacks (Cyrillic, Chinese, Japanese, Korean, symbols, emoji) is drawn with another
  installed face that has it, and failing that with Inter. A character nobody has shows the chosen face's own
  missing-character box.
- Letters are shaped properly: kerning, ligatures and combining marks work. Ligatures are switched off while Spacing X
  is not 0, so spaced letters stay apart.
- Colour emoji are drawn in their own colours, scaled to the size of the text and sitting on its baseline, whatever
  the **Colour** of the block; only **Opacity** fades them. This works with the formats system emoji fonts use: bitmaps
  (Noto Color Emoji, Apple Color Emoji) and layered vector glyphs (`COLR`, as in Segoe UI Emoji; gradients and
  transforms are drawn, the blend modes beyond the Porter-Duff ones fall back to plain layering). A character is
  looked up first in a face that has it in colour. If the machine has no colour emoji font, an emoji a font only has as
  an outline draws in the block's colour, and one nobody has shows the missing-character box. A very large emoji can look
  soft for a moment the first time, while its sharp picture is drawn.
- A variable font, such as Bahnschrift or Segoe UI Variable, lists every weight it reaches, from Thin to Black.
- Hebrew and Arabic read from right to left, with the numbers and Latin words in them from left to right. The first letter
  with a direction sets that of the line.
- Tabs become spaces, and other control characters are dropped.

### Position, rotation and spacing

Position X and Y place the centre of the whole block, so the text can be moved off screen (down to -1 and up to 2 of the
composition). Rotation turns the block about its centre. Spacing X (tracking) and Spacing Y (leading) are counted in
ems, a unit of the font's size, so they scale with Size.

### One line at a time

With **Lines** on **One** a text block shows a single line of its text.

- **Previous** and **Next** buttons step the starting line by hand. Empty lines are skipped and the line numbers wrap
  round. The choice is part of the project (it enters the undo history), so a saved show opens where it was left.
- **Advance** steps to the next line automatically every 1, 2, 4, 8 or 16 beats of the grid's clock, counted from the
  line set by hand. Stepping on the grid's beats rather than on the moment of the launch keeps the changes on the beat.
  It goes round the lines that are not empty.
- A **readout** shows `shown / total` for a playing clip: the line on screen now and how many lines hold text. While the
  clip is not playing it shows the line you have set.

A text block with no text (or only blanks) draws nothing.

## Animated Text · `animatedText`

A text whose letters, words or lines come in, move and leave one by one, over a transparent background. It has the
fonts and the look of a [Text Block](#text-block-text), and all of its lines show together.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Text | up to 500 characters | Text | What it says, in one line or several. |
| Entrance | see below | Up | How the text comes in, at the start of the clip. |
| Motion | see below | None | How the text moves while it is there. |
| Exit | the same as Entrance | Fade | How the text leaves, at the end of the clip. |
| Animate by | Letter, Word, Line, Block | Letter | The parts that are animated one by one. |
| Order | First to last, Last to first, From the middle, From the ends, Random | First to last | Which parts come in and leave first. |
| In and out time | 0.05 to 10 s | 1 s | How long the entrance takes, and the exit. |
| Stagger | 0 to 100% | 70% | How much the parts wait for one another: 0 is all at once, 100% is one after another. |
| Beats per pass | 0.25 to 64 | 4 | How many beats one pass of the motion takes. |
| Amount | 0 to 200% | 100% | How strong the motion is. |
| Size | 0.01 to 2 | 0.2 | Height of the font as a share of the composition's height. |
| Font, Style, Colour, Opacity, Align, Position, Rotation, Spacing X, Spacing Y | as for a Text Block | as for a Text Block | How the text looks. |

The inspector hides the settings that the chosen animations do not use.

**Entrance** and **Exit**. An exit is the entrance played backwards, but for those with a direction, which go on the way
they came: a text that comes in Up leaves upwards too.

| Name | Does |
| --- | --- |
| None | The text is there from the start, or until the end. |
| Typed | Each part shows at once. With Stagger at 100% it is a typewriter. |
| Fade | From clear to solid. |
| Up, Down, Left, Right | Slides that way while it fades in. |
| Grow, Shrink | From nothing to its size, or from three times its size. As an exit they are **Shrink away** and **Grow away**. |
| Pop | Grows a little past its size and comes back. |
| Bounce | Falls into its place and bounces. |
| Spin | Turns once while it grows. |
| Flip | Turns about its upright axis, as a card. |
| Scatter | Flies in from anywhere around. |
| Scramble | Runs through other letters of the text before its own. |

**Motion** follows the beat clock of the grid, one pass every *Beats per pass*, so it moves with a tap or a change of
tempo. Set it to 1 for a pulse on every beat.

| Name | Does |
| --- | --- |
| Wave, Bounce, Swing | Each part goes up and down, jumps, or tilts to both sides, a little after the one before. |
| Pulse | The parts grow at the start of each pass and settle. |
| Shake | The parts tremble in their places. |
| Spin, Flip | The parts turn round, once a pass. Amount does not change them. |
| Float | Each part drifts about by itself. |
| Blink | The text shows for half of the pass. With less Amount it only dims for the other half. |
| Shimmer | A light runs through the parts. |
| Rainbow | The colours of the rainbow run through the parts, mixed with the text's own when Amount is under 100%. |
| Scroll left, right, up, down | The whole text crosses the composition from outside one edge to outside the other. |
| Rain | Copies of the text fall without end, as in [Logo Rain](#logo-rain) (see [A rain of text](#a-rain-of-text)). |

### A rain of text

With **Motion** at Rain, copies of the text fall at several depths, turning in 3D. **Animate by** says what falls: Block
rains the whole text, Line and Word rain its lines or words, and Letter its letters, each copy one of them by chance. Up
to 64 different ones fall, the first in the text.

The copies have the font, style, colour, spacing and opacity of the text, and **Size** is that of the nearest ones. These
settings show only with Rain:

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Density | 0 to 100% | 35% | How many copies there are. |
| Depth | 0 to 100% | 60% | How much smaller, slower and dimmer the far copies are. |
| Tilt | 0 to 180° | 12° | The most a copy is turned, to either side. |
| Sway | 0 to 100% | 30% | How much the copies swing as they fall. |
| Turns X, Turns Y, Turns Z | 0 to 20, whole | 0, 6, 0 | How many times a copy turns round each axis in 20 seconds at normal speed. |
| Rock X, Rock Y | 0 to 100% | 0% | How far the copies rock to either side of those axes. With Turns X and Turns Y at 0 the text never shows its back, so it can always be read. |
| Thickness | 0 to 100% | 30% | How deep the copies are. |
| Light | 0 to 100% | 60% | A lamp that shades the copies as they turn. |

The rain has no beginning or end, so Entrance, Exit and their settings, Beats per pass, Amount, Position and Rotation do
nothing and are hidden, and the clip has the transport of the [clips made of particles](#clips-made-of-particles). To move
or turn the whole rain, use the clip's **Transform**. Copies are at most 60% of the composition's height, and very small
text is drawn at 2% of it.

A text over a video of a CUE timeline cannot rain, as it has an end.

### The length of an animated text

The entrance and the exit are at the two ends of the clip's **Duration** (10 s in a new clip), and a scroll crosses the
composition in that time, so a longer Duration is a slower ticker. A clip too short for both gives half of it to each.
**At the end** then says what follows:

- **Loop** (the default) plays the whole of it again, so the text comes in and leaves over and over.
- **Hold** stays as the clip ends. With Exit at None the text comes in once and stays until another clip replaces it.
- **Once** shows nothing after the exit, and **Ping pong** plays it backwards.

In and out time, Stagger and Beats per pass cannot be modulated: where each part is comes from them, so changing one would
make the text jump.

## Countdown · `countdown`

A clock that counts down to zero over a transparent background, such as the time left before a show starts. It is drawn
like one line of a [Text Block](#text-block-text), with the same fonts.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Time (HH:MM:SS) | 1 second to 99:59:59 | 5:00 | How long it counts, which is also how long the clip lasts, and the parts the clock shows. |
| Font | any installed family | Inter | The font family. |
| Style | Regular, Bold, Italic, Bold Italic | Bold | The face of the family. |
| Size | 0.01 to 2 | 0.25 | Height of the font as a share of the composition's height. |
| Colour | any colour | #ffffff | The colour of the clock. |
| Opacity | 0 to 1 | 1 | How solid the clock is. |
| Position X, Position Y | -1 to 2 | 0.5 | Centre of the clock, as a share of the composition's width and height. |
| Rotation | -360 to 360° | 0° | Turn of the clock, clockwise. |
| Spacing X (tracking) | -0.5 to 2 em | 0 | Extra space between the characters. |

### The format of the time

The clock shows the parts the time has, from the start to zero. Type seconds alone, minutes and seconds, or hours,
minutes and seconds:

| Typed | Clock |
| --- | --- |
| `45` | 45, 44, 43 … 0 |
| `120` or `2:00` | 2:00, 1:59, 1:58 … 0:00 |
| `2:00:00` or `7200` | 2:00:00, 1:59:59, 1:59:58 … 0:00:00 |

- The first part can hold more than its unit and is carried over: `90:00` becomes 1:30:00.
- The parts after a colon are two digits from 00 to 59. Anything else, such as `1:75`, `1:5` or letters, is refused with
  a message and the time stays as it was.
- A first part of zero is kept, so `0:05:00` shows the hours all along.

Every digit takes the same room, whatever the font, so the clock does not shake as it counts.

### The transport of a countdown

The count starts when the clip is launched, and launching it again starts it over. A countdown always lasts the time it
counts, so its clip has no Duration, Speed, Tempo or Region, and its speed cannot be mapped or linked to a dashboard. It
has these controls:

- **Direction**: Forward or Pause. Pausing stops the clock where it is.
- **At the end**: **Hold** (the default) stays at zero until another clip replaces it, **Once** shows nothing from
  then on, and **Loop** starts the count over. The layer's autopilot goes on to the next clip at zero in all three.
- The **strip** and the **cues**, which move the clock to another moment of the count.

Changing the time while the clip plays keeps what has already gone by.

## Clock · `clock`

A clock over a transparent background. It is drawn like one line of a [Text Block](#text-block-text), with digits of a
fixed width.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Shows | Time of day, Time elapsed, Timecode | Time of day | What the clock shows, see below. |
| 12 hours (AM/PM) | on, off | off | Time of day only: 12 hours with AM and PM, instead of 24. |
| Seconds | on, off | on | Time of day only: whether the seconds are shown. |
| Font, Style, Size, Colour, Opacity, Position, Rotation, Spacing X | as for a [Countdown](#countdown-countdown) | as for a Countdown | How the clock looks. |

- **Time of day** is that of the computer Xhape runs on.
- **Time elapsed** counts up from the launch of the clip: 0:00, 0:01, and 1:00:00 once an hour has gone by. Launching the
  clip again starts it over.
- **Timecode** is that of the show's clock, with its frames: Xhape's own when the clock is INT, or the LTC or MTC coming in
  (see [the timecode clock](vj-mode.md#the-timecode-clock)). It stays where the timecode stops, and shows `--:--:--:--` while no LTC or MTC has
  come in. While the show has one of these clips, the LTC or MTC input chosen stays open.

A clock has no length, so its clip has no transport and nothing happens at the end: it stays until another clip replaces
it, and the layer's autopilot does not go on from it. In **Preview**, Time elapsed counts from when the clip was selected.

## QR Code · `qrCode`

The QR code of a link or of any other text, such as a song request page, a vote or the address of a profile. It is made
again as soon as the text changes, and needs no connection.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Text | up to 1000 bytes | `https://xhape.app` | What the code says. A link needs its `https://` for a phone to offer to open it. |
| Colour | `#rrggbb` | black | The colour of the squares. |
| Background | `#rrggbb` | white | The colour behind them. |
| Size | 0.01 to 2 | 0.6 | The side of the code with its margin, as a share of the composition's height. |
| Margin | 0 to 10, whole | 4 | The blank border, in squares of the code. Phones expect 4. |
| Xhape icon | on, off | on | Xhape's symbol over the middle of the code, in its colours, as in the code of the web remote. The code then always has the High correction, so it is read all the same. |
| Error correction | Low, Medium, Quartile, High | Medium | Only without the icon. How much of the code can be hidden and still be read: about 7, 15, 25 or 30%. More correction makes a code of more and smaller squares. |
| Opacity | 0 to 1 | 1 | How solid the code is. |
| Position X, Position Y | -1 to 2 | 0.5 | Centre of the code, as a share of the composition's width and height. |

For a code that is read from far away, keep the text short, the size large and the colours far apart, with the squares
darker than the background. An accented letter takes two bytes and an emoji four. Effects on the clip or its layer change the picture of the code too: check it with a phone at the distance of the public.

## Outline · `outline`

The outline of the slices of the [Advanced Output](video-output.md), over a transparent background, as Resolume's Slice
Outline and Slice Snake. It is drawn at each slice's **input**, the part of the composition the slice takes, so once
the composition goes through the mapping the line lands on the edges of each slice at the output. A slice whose input is
turned is outlined turned, its corners, the start of the line and a sweep's direction all following it. A slice with a
[shape](video-output.md#shapes) is outlined along that shape, curves included, from its first point. Hidden slices and the
slices of screens that are off are skipped, and with no slices nothing is drawn.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | `#rrggbb` | white | The colour of the line and the fill. |
| Width | 1 to 200 | 4 | The width of the line, in pixels of the composition. |
| Radius | 0 to 500 | 0 | How round the corners are, in pixels of the composition; 0 is sharp. It is kept to half the short side of each slice, and in a shape to half of each of its lines. |
| Fill | 0 to 1 | 0 | How solid the inside of each slice is, in the same colour. |
| Length | 0 to 1 | 1 | The fraction of each slice's perimeter drawn. Below 1 the line is a **snake**. |
| Offset | 0 to 1 | 0 | Where along the perimeter the drawn part starts, clockwise from the top left corner, or from the first point of a shape; it wraps round. |
| Position | Inside, Center, Outside | Inside | Where the line sits against the edge of the slice. |
| Motion | Static, Clockwise, Anticlockwise, Left to right, Right to left, Top to bottom, Bottom to top | Static | How the line moves with the beats of the grid. See below. |
| Mirror | on / off | off | Also draws the motion mirrored. |
| Beats per pass | 0.25 to 64 | 4 | How many beats one pass of the motion takes. |
| Slices mode | Together, Chase by slice | Together | Whether every slice moves at once, or one slice at a time. |
| Slices | the project's slices | all | The slices to outline, ticked in a list, with their screen when several have slices. **All slices** draws every one. |

**Motion** animates the line over the beat clock of the grid, one pass every *Beats per pass*:

- **Clockwise** and **Anticlockwise** run the drawn part round the perimeter of each slice, starting from **Offset**.
  A Length of 1 draws a quarter of the perimeter; set a smaller one for a shorter snake.
- **Left to right**, **Right to left**, **Top to bottom** and **Bottom to top** sweep a band across each slice that
  shows the line (and fill) only inside it. **Length** is the band's share of the slice; it enters and leaves whole.
- **Mirror** adds the motion reflected: a second part going the other way round from the start point, or a second
  band coming in from the opposite side.
- **Chase by slice** draws one slice at a time, each for one pass of the motion, in the order the slices are listed;
  with *Static* it just lights them in turn.

Without a beat clock the motion stays at its start. Modulate **Offset** with a sawtooth LFO for other movements. Where slices overlap, the stronger of
their pixels shows. The graphics card draws the line at the size of the composition, and a static outline only once, not on every frame. Slices are made in the Advanced Output.

## Chaser · `chaser`

A beat-synced strobe that runs across the slices of the [Advanced Output](video-output.md), over a transparent
background, as Hybrid Constructs' Chaser for Resolume. Each step lights one slice, filled with the colour at the
slice's **input** (the part of the composition it takes, turned when it is, and only its [shape](video-output.md#shapes) when it has one), then the next. It follows the beat clock of the grid, so a
tap or [Ableton Link](vj-mode.md#ableton-link) tempo change moves it. Hidden slices and the slices of screens that are off are
skipped, and with no slices nothing is drawn.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | `#rrggbb` | white | The colour of the lit slices. |
| Beats | 0.0625 to 16 | 1 | The beats a step takes. The step is counted from the beats the grid's clock has counted, as a text block's lines are. |
| Flash | 0.01 to 1 | 0.5 | The part of each step the slice is lit at full. |
| Fade | 0 to 1 | 0 | The part of a step, after the flash, over which the light fades out. 0 is a hard strobe. |
| Echoes | 0 to 8, whole | 0 | How many previous steps stay lit, each dimmer than the one after it. |
| Pattern | Forward, Backward, Ping pong, Random, Odd even, All | Forward | The order the slices are lit in. |
| Order | List, Left to right, Top to bottom | List | How the slices are numbered for the chase. |
| Slices | the project's slices | all | The slices to chase, ticked in a list, with their screen when several have slices. **All slices** chases every one. |

Patterns: **Forward** goes through the slices and starts again, **Backward** goes the other way, **Ping pong** goes
there and back, **Random** lights every slice once in a shuffled order, round after round, never the same one twice
in a row, **Odd even** lights the first, third, fifth... slices together and then the second, fourth... and **All**
lights every slice together, a plain strobe through the shape of the slices.

Order **List** is the order of the Advanced Output, screen by screen and slice by slice. **Left to right** and **Top
to bottom** sort by the centre of each slice's input, the other axis breaking ties. Each echo keeps the brightness
`1 - k / (echoes + 1)` of its step `k` back, whatever the flash. Where slices overlap, the brighter shows. Between
flashes, with no echoes, nothing is drawn.

## Spectrum · `spectrum`

How loud each pitch of the sound is, from 30 Hz on the left to 16 kHz on the right, over a transparent background. It
draws [the sound the show listens to](#the-sound-they-draw).

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| From | `#rrggbb` | `#00b4ff` | The colour where a bar starts. |
| To | `#rrggbb` | `#ff3cac` | The colour a bar reaches at full height. |
| Style | Bars, Line, Radial | Bars | Bars side by side, a line through their tops, or bars round a circle, clockwise from the top. |
| Bars | 4 to 128, whole | 48 | How many bars, or points of the line. |
| Gap | 0 to 90% | 25% | The part of its room each bar leaves free. Not used by the line. |
| Width | 1 to 200 | 4 | The width of the line, in pixels of the composition. Only for the line. |
| Gain | 10 to 400% | 100% | How much the bars are stretched. They stop at full height. |
| Mirror | on / off | off | Grows from the middle up and down. With Radial, both halves of the circle are the same. |

The loudest pitch of the last seconds reaches full height, whatever the volume, and what is 50 dB under it shows
nothing. A bar jumps up at once and takes 0.4 s to fall from full height.

## Waveform · `waveform`

The wave of the sound, as an oscilloscope draws it, over a transparent background: about 21 milliseconds, starting where
the wave rises, so a steady note stands still. It draws [the sound the show listens to](#the-sound-they-draw), and a
flat line, or a plain circle, in silence.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | `#rrggbb` | white | The colour of the line. |
| Style | Line, Circle | Line | Across the composition, or closed round a circle. |
| Width | 1 to 200 | 4 | The width of the line, in pixels of the composition. |
| Gain | 10 to 400% | 100% | How much the wave is stretched. It stops at the edges. |

## Particles · `particles`

Particles over a transparent background, each of a colour between two, at different distances: the near ones are bigger
and faster. They move by themselves, and [the sound](#the-sound-they-draw) pushes them and makes them grow.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| From, To | `#rrggbb` | white, `#00b4ff` | The two colours. |
| Count | 1 to 1000, whole | 200 | How many there are. |
| Size | 0.2 to 10% | 1.2% | The size of the nearest ones, as a part of the composition's height. |
| Softness | 0 to 100% | 50% | How much of each one fades towards its edge. 0 is a hard disc. |
| Flow | Up, Down, Left, Right, Outwards, Inwards, Drift | Up | Where they go: across the composition, out of its middle or into it, or each wandering about. |
| Speed | 0 to 2 | 0.1 | How fast they go by themselves, in compositions a second. |
| Band | the bands of [the audio modulation](vj-mode.md#modulation) | Low | The part of the sound that pushes them. |
| Sound push | 0 to 2 | 0.5 | How much faster they go with that band at full, in compositions a second. |
| Sound growth | 0 to 200% | 100% | How much bigger they get with that band at full. |

The sound only ever pushes them the way they go, so they surge with each kick and never jump back. With
Speed at 0 they wait for the sound. **Speed** and **Sound push** cannot be modulated or mapped: where a particle is comes from how long it has been
moving, so changing either one moves them all to another place at once. Many big particles are drawn at a lower
resolution, which their soft edges hide.

### Clips made of particles

Particles, [Logo Rain](#logo-rain), an [Animated Text that rains](#a-rain-of-text) and any graph of your own with a
**Rain** node go on for as long as their clip plays:
they do not loop, end or start over. Their **Transport** has no strip, region or cues, and nothing happens at
an end. It has three settings:

- **Duration** is only how long the layer's [autopilot](vj-mode.md#autopilot) leaves the clip on. The cell then counts
  down to the next clip. Without autopilot, or with no other clip to go to, the particles go on.
- **Speed** makes them all faster or slower, and moving it never makes them jump.
- **Direction** has the buttons of any clip, which here move the generator: backwards makes the rain rise and Particles
  go against their Flow, pause holds them still and forwards lets them go on. They turn round where they are, with no
  jump, and the sound pushes Particles the way they go. Random slices cannot be chosen, as there is nothing to cut.
  A pause does not stop the autopilot, which counts the Duration all the same.

An envelope that follows the clip runs once in each Duration. A show saved before keeps the transport its clips had in
the file, but only their speed, duration and direction count, and one in random slices plays forwards.

### The sound they draw

Spectrum, Waveform and Particles draw the sound chosen in Preferences on the **Audio analysis** page: the show's own
sound, which is the sound of its clips (the default), or a channel of an audio input. To follow a DJ or a band, bring
their sound in through an input and choose it there. With the source off, or in silence, the spectrum is empty, the wave
is flat and the particles move by themselves. Xhape listens while the show has one of these clips, or a graph that reads
the sound, such as [3D Logo](#_3d-logo), playing or not.

## Live input · `liveInput`

The picture of a camera or a capture card, like a source in Resolume. The clip stores the device by **name**, so the
project finds it again on the same machine. The picture keeps its shape: the clip's **Fit** sizes it into the
composition as it does a video (Layer, Fit, Fill, Stretch or Original), so a phone held upright shows whole with **Fit** and
covers the composition with **Fill**.
Pick the device in the clip inspector, from the cameras the computer lists; if it lists none, type the name.
[NDI sources](#ndi-sources) of the network, [phones and other devices](#phones-and-other-devices-as-cameras) that send
their camera and, on Windows, [Spout sources](#spout-sources) of other programs are in the same list.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Device | a camera or capture card the system lists, an NDI or Spout source, or a camera of the web remote | none | The device shown. The **↻** button looks for devices again, for one plugged in after Xhape started. |
| Resolution | Auto, 1280 × 720, 1920 × 1080, 3840 × 2160 | Auto | The picture size asked of the device. Only for those of this computer. |
| Frame rate | Auto, 25, 30, 50, 59.94, 60 | Auto | The frame rate asked of the device. Only for those of this computer. |
| People only | on, off | off | Cuts out the people in the picture, with no green screen: the rest is transparent and the layers below show through. See [People only](#people-only). |
| Background | Transparent, Blurred, Very blurred | Transparent | What is behind the people. Only with People only on. |
| Sound | on, off | on | Plays the sound of an NDI source. Only for NDI. |
| Low bandwidth | on, off | off | Receives the small preview of an NDI source. Only for NDI. |

- A device that is missing is a normal state, never an error: with no device chosen, or one that is not connected, the
  clip draws **black** and the inspector says "Not connected". Xhape keeps trying to open it, so the picture appears by
  itself when the device is plugged in.
- Xhape opens the device when a clip that uses it plays and closes it when no clip showing it is left. Clips that show the
  same device share it.
- A device that does not offer the Resolution or Frame rate asked is opened as Auto and the inspector says "This device
  doesn't offer that format, using Auto".
- A device another app holds (OBS or the Elgato utility, for example) is **in use**, not missing: the inspector says so, the
  clip stays black, and Xhape keeps trying, so the picture appears once the other app lets go.
- The picture keeps the device's size, scaled down only to fit inside the composition (a 4K card on a 1080p composition is
  shown at 1080p; a 1080p card is never enlarged). The picture follows the device, not the grid's clock, so it is
  live and the clip has no length: it plays until something replaces it, shows no countdown, and has no Duration,
  At the end, region, speed, direction, tempo or cues (the inspector leaves them out).
- The colours are read as the device says they are (BT.601, BT.709 or BT.2020), and as BT.601 when it does not say.
- The first time, macOS asks to let Xhape use the camera; allow it in System Settings > Privacy & Security > Camera if it
  was refused. Windows lists DirectShow devices, macOS AVFoundation ones and Linux Video4Linux ones (`/dev/video*`).
- It has no numbers to modulate.

### People only

Shows only the people of the picture, over the layers below, without a green screen. It works with every source of the
list: cameras, capture cards, NDI, Spout and phones.

- It runs on the graphics card, through Direct3D 12 on Windows and Vulkan on Linux, and nothing leaves the computer. The
  people appear one picture later than the whole input would, about 6 ms of graphics card for each one on an RTX 4080. If
  the card cannot keep up, pictures of the input are skipped and the output does not slow down.
- The first time takes a moment to load: until then, and while the input is not connected, the clip shows nothing.
- It is made for people, one or several, seen whole or from the waist up. What they hold may be cut away, and thin or
  fast things, such as fingers, get soft edges. Even light and a background unlike their clothes help.
- One input can be in two clips at once, whole in one layer and with only its people in another above it, for example to
  put a text between the two.
- **Background** says what is behind the people. **Blurred** and **Very blurred** put the rest of the picture there out of
  focus, with no trace of the people in it, so the clip fills its frame as a camera does.
- **To change the background**, leave it on Transparent and play anything in a layer below: a video, a picture, a generator.
- **Neon and trails:** the [Silhouette effects](vj-effects.md#silhouette) draw a neon outline that follows the music or leave a
  trail behind the people. They need a Transparent background. To have them over the blurred room, play the input in
  two layers: below with the background Blurred, and above Transparent with the effect.
- **A video inside the people:** make the input the [mask](vj-mode.md#layer-routing-and-masks) of the layer with the video or the
  generator, by **Shape**, and turn on **Route only** in the layer of the input.
- Where it cannot run, the clip shows the whole input, a message says so and the log says why
  (see [Logging and diagnostics](diagnostics.md)).

### Capture cards

Cards such as the Elgato HD60 S+ / HD60 X and the Cam Link 4K appear as cameras.

- One app at a time: a card can be open in a single program, so close OBS, the Elgato utility or a browser tab that uses it.
- A source with HDCP on (a console, for example) shows black: turn HDCP off at the source.
- Older Elgato models (HD60 without S, HD60 Pro) need Elgato's driver to appear as a DirectShow device on Windows.
- The card's HDMI audio is not captured yet.
- On Windows Xhape raises DirectShow's real-time buffer to stop dropped frames at 1080p60, and every system opens with low
  latency, keeping only the newest picture.

### NDI sources

NDI® sends video over the network. Every source Xhape finds is in the **Device** list as `NDI · COMPUTER (source)`:
cameras, other computers, phones, or another Xhape that [sends a screen](video-output.md#sending-a-screen-through-ndi).

- Receiving needs the free **NDI runtime** on this computer. **Preferences > Application > NDI** says whether it is installed and
  has a button to download it; start Xhape again after installing it.
- A source takes a few seconds to appear after Xhape starts looking: press **↻** again. For a source on another network,
  type its computer's IP address in **Preferences > Application > NDI**.
- The picture has the size and rate the source sends, and its transparency: a title with a clear background lies over the
  layers below. A source larger than the composition is scaled down to it.
- A source that is not there draws black until it appears. One that leaves while it is on show keeps its last picture, and
  goes on by itself when it comes back. While a clip shows it, the source is told it is on air (its tally light turns red).
- Its sound plays with the clip, on the outputs of the VJ sound, at the volume of the clip, its layer and the master. Turn
  **Sound** off to leave it out. It is heard 40 ms or more after it arrives, more on a network that delays it. A source
  that this same Xhape sends is shown but not heard, since its sound would go round and round.
- **Low bandwidth** receives the small preview that a source makes of its picture, usually 640 pixels wide, which takes far
  less of the network. Use it for a small picture or a busy network.
- In a [graph](vj-graph-editor.md) a source is only a picture: whole, and with no sound.
- Closing the show lets go of every source and camera.

NDI® is a registered trademark of Vizrt NDI AB. See [ndi.video](https://ndi.video/).

### Phones and other devices as cameras

A phone, a tablet or another computer can send its camera, and some of them their screen, from its browser, with nothing
to install and no NDI: see [A device as a camera](web-remote.md#a-device-as-a-camera). While it sends, it is in the **Device** list as `Web · name`,
with the name the device gave when it joined.

- Press **↻** if the list was open before the device started sending.
- The clip knows it by its name, so it finds it again when the device reconnects. Meanwhile it keeps the last picture.
  Before the first picture it draws black.
- Two devices with the same name are told apart with a number: `Web · Phone (2)`.
- Only the picture is sent, up to 1080p at 60 pictures a second; the browser lowers it when the Wi-Fi is not enough.
  Turning the phone turns the picture.
- Up to 8 devices send at once. Xhape decodes only those that a clip shows.

### Spout sources

Spout shares video between the programs of one **Windows** computer, with nothing to install and no network. What the
other programs share is in the **Device** list as `Spout · <name>`, for example what TouchDesigner, OBS or a game sends.

- A program appears once it is sending: press **↻** if it started after the list was made.
- The picture has the size the program sends, and its transparency when its texture has any. A program that leaves its texture
  transparent without meaning to looks clear here: have it send an opaque picture.
- A source that is not there draws black until it appears. One that leaves while it is on show keeps its last picture, and
  goes on by itself when it comes back.
- Spout carries no sound.
- Textures of 8, 10 and 16 bits for each colour are received, and shown with 8. Those of 8 bits with transparency, the
  usual ones, stay on the graphics card; the others go through memory, as all do while **Preferences > Application > Graphics > Keep decoded
  video on the GPU** is off or Xhape draws on another card.

It is stored as `{ "kind": "liveInput", "device": "<name>", "size": "auto", "rate": "auto", "lowBandwidth": false, "sound": true }`, where `size` is `auto`,
`1280x720`, `1920x1080` or `3840x2160` and `rate` is `auto`, `25`, `30`, `50`, `59.94` or `60`; a file without them
reads as `auto`, with `lowBandwidth` false and `sound` true. The `device` of an NDI source is `ndi:` and its name, and that of a Spout one `spout:` and its name (see the
[project format](project-format.md)).

## Duration of generators and stills

A generator, like a still image, has no file with a length, so its clip has a **Duration**, set in the Transport
section of the Clip inspector. It is the length the clip's transport (region, cues, loop, once, tempo) runs over.

| Setting | Range | Default |
| --- | --- | --- |
| Duration | 0.1 s to 1 h (3600 s) | 10 s |

With the clip set to loop, the clip restarts after the Duration (a strobe and noise start their phase over); set to
once, the layer shows nothing after it. The countdown on the cell counts down what is left of it. See
[clip transport](vj-mode.md#clip-transport). A [Countdown](#countdown-countdown) lasts the time it counts instead.

## Modulating generator numbers

The "~" button next to a number drives it with an LFO or the sound (see [modulation](vj-mode.md#modulation)). The
numbers that can be modulated:

| Generator | Modulatable |
| --- | --- |
| Solid Color | none |
| Strobe | Rate, Flash |
| Gradient | Angle |
| Color Bars | none |
| Noise | Rate |
| Text Block | Size, Opacity, Position X, Position Y, Rotation, Spacing X, Spacing Y |
| Animated Text | Amount, Size, Opacity, Position X, Position Y, Rotation, Spacing X, Spacing Y; with Rain, Size, Opacity, Spacing X, Spacing Y and all the settings of the rain |
| QR Code | Size, Opacity, Position X, Position Y |
| Outline | Width, Radius, Fill, Length, Offset, Beats per pass |
| Chaser | Beats, Flash, Fade, Echoes |
| Spectrum | Bars, Gap, Width, Gain |
| Waveform | Width, Gain |
| Particles | Count, Size, Softness, Sound growth |

Colours, the text itself, the font, style, alignment, Lines, Line and Advance cannot be modulated. A modulated value
stays within the range of its setting. Moving values are rounded to about a pixel, so a slow value costs nothing; very
fast modulation of Size, Spacing X or Spacing Y makes the text be drawn again at each step and is the most expensive
case.
