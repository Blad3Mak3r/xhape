# VJ effects

An effect changes the picture of a clip, a layer, a group or the whole composition. Xhape has 45 built-in effects in nine categories,
listed here as the **Effects** tab of the media browser groups them. For the rest of VJ mode see the
[VJ mode guide](vj-mode.md); for the pictures Xhape makes itself see [VJ generators](vj-generators.md).

Each entry is headed by the effect's name and its file name in backticks, `like this`, which is what appears in the
project file.

The clips of a timeline show take most of them too: see [Effects on a clip](timeline-editing.md#effects-on-a-clip).

## Effect stacks

- Every clip, every layer and the composition has its own **stack** of effects, shown under **Effects** in the
  inspector's Clip, Layer and Composition tabs.
- A stack holds up to **16** effects. They apply from the top down. A clip's stack applies first, then its layer's, so a
  layer's effects reach every clip on it, including both clips while a transition runs.
- Add an effect by dragging it from the browser onto a grid clip, a layer header, an inspector stack, the Output panel
  or the composition bar. Double click adds it to the selected clip (or layer, or to the composition while the
  Composition tab is shown). **Add effect** in a stack picks from a list grouped by category.
- In the stack each effect can be **bypassed** (it keeps its place and settings), folded shut, duplicated, reset to its
  starting settings, moved with its grip or the arrows, and removed. A badge on the clip and the layer header counts
  the effects.
- On the composition, a switch next to the **FX n** badge bypasses the whole stack at once, for the stage.
- The order matters for most effects. A few kinds are worked out in fixed groups (all the distortions, then the blurs
  and colour splits, then the colour effects), so a blur placed below a threshold still blurs first. A LUT, a Silhouette or a Graph effect splits the
  stack: what is above it is finished before it, and what is below starts from its result.

### Where an effect works

| Where | Which effects |
| --- | --- |
| Clip, layer, group or composition | Every effect except Feedback, Trails and Bloom. A group's stack applies to the mix of its layers, before the group's blend. |
| Composition only | Feedback, Trails and Bloom. They need the frames before the current one, or the pixels around each pixel. A clip or a layer refuses them. |

The composition's stack applies to the final mix of all the layers, before the output mapping.

### Effect presets

A **preset** is a named set of settings, kept for the user and shared by every show (see
[Presets and templates](vj-mode.md#presets-and-templates)). The bookmark button in an effect's header lists the presets
of its kind and **Save as preset…** adds one. A preset keeps the settings of the effect (and its modulation, and whether
it is bypassed); applying it to an effect sets the settings the preset has, brought into range, and leaves the effect's
place, bypass and any setting the preset lacks (a preset saved before the effect gained a setting) as they were. A
preset only applies to an effect of its own kind. The same button in the header of a stack saves the whole stack as one
preset, and adds the effects of any preset to the end of the stack with new ids, as long as the stack has room (16) and
a composition-only effect goes only to the composition. Presets are also listed under each effect in the browser.

### Settings

- Settings counted in **%** are stored from 0 to 1 and shown as percentages. The ranges below are as the inspector shows
  them.
- A setting that is a number can be **modulated** (the "~" button next to it): an LFO or the sound moves it between a
  minimum and a maximum you choose. See [modulation](vj-mode.md#modulation). Choices, colours and switches cannot be
  modulated. A whole-number setting (segments, columns, rows, levels, lines) is rounded as it moves. The pace settings
  (Rate and Cycle) are not modulated either.
- **X** and **Y** settings that are a centre run from 0 (left or top) to 100% (right or bottom); 50% is the middle.

### Pace

Effects that move with time share three settings. A cycle is what the effect says it is (a turn of a spin, a period of a
wave, a step of a glitch).

| Setting | Range | Does |
| --- | --- | --- |
| Sync | Free, Beats | Free counts cycles in Hz. Beats locks one cycle to a length in beats of the show's tempo, so it follows the BPM and TAP. |
| Rate | 0 to 30 Hz | Cycles a second when Sync is Free. 0 stands still. |
| Cycle (beats) | 1/4, 1/2, 1, 2, 4, 8 or 16 beats | Length of one cycle when Sync is Beats. |

Every animated effect below starts on Free, except [Pulse](#pulse-pulse), which starts on Beats. Its starting Rate and Cycle are given in its entry.

### Graph · `graph`

Save an Effect patch in Graph, then add it to a clip, layer, group or composition stack. Its **Input A** node reads
the picture at that point in the stack, and the selected output becomes the input to the next effect. Built-in effects
on each side of a Graph keep their usual processing stages. Feedback and Trails still run before the composition's
stateless effects, and Bloom runs after them.

Edit the patch in Graph to update every stack that uses it. A row can be reordered, duplicated, bypassed or removed.
If its patch is missing, Xhape keeps the reference and skips the row. An effect preset stores the patch ID, so the patch
must also be available in any project that uses that preset.

Four effect graphs come built in, listed first under **Graph effects** in the browser and the **Add effect** menu, and
in the Graph editor under **Built-in presets** (**Edit a copy** to change one). They need no patch in the project:

| Graph effect | File name | What it does |
| --- | --- | --- |
| **Soft Glow** | `builtin/soft-glow` | Blooms the bright parts of the picture into a soft halo. |
| **Echo Trails** | `builtin/echo-trails` | Leaves a fading trail of the last frames behind what moves. |
| **RGB Split** | `builtin/rgb-split` | Pulls the red and blue channels apart sideways, so edges show coloured fringes. |
| **Kaleido Mirror** | `builtin/kaleido-mirror` | Mirrors the picture on both axes and folds it into six slowly turning segments. |

## Colour

### Brightness · `brightness`

Adds or removes light from every colour.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | -100 to 100% | 0% | Light added to every colour. 0 changes nothing. |

### Contrast · `contrast`

Spreads the colours away from mid grey, or squeezes them towards it.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 400% | 100% | Above 100% increases contrast, below flattens towards grey. 100% changes nothing. |

### Saturation · `saturation`

From black and white to vivid colour.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 400% | 100% | 0% is grey, above 100% pushes the colours further from their grey. 100% changes nothing. |

### Hue · `hue`

Turns every colour round the colour wheel.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Angle | -180 to 180° | 0° | How far the colours turn. 0 changes nothing. |

### Tint · `tint`

Washes the picture with one colour.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #ff8800 | The tint. |
| Amount | 0 to 100% | 50% | How far the picture's grey goes towards the colour. |

### Invert · `invert`

Turns the picture into its negative.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 100% | How far the colours go towards their negative. |

### Levels · `levels`

Sets the black and white points of the picture and bends its mid tones.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Black | 0 to 100% | 0% | The level that becomes black. |
| White | 0 to 100% | 100% | The level that becomes white. |
| Gamma | 0.1 to 4 | 1 | Bends the mid tones. 1 changes nothing. |

### Colorize · `colorize`

Paints the picture's greys from a dark colour to a light one (a gradient map).

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Dark | any colour | #1a0b3d | The colour of the darkest parts. |
| Light | any colour | #ffb347 | The colour of the lightest parts. |
| Amount | 0 to 100% | 100% | How far the picture goes towards the painted version. |

### Solarize · `solarize`

Turns the light tones into their negative.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Threshold | 0 to 100% | 50% | Colours above this level are inverted. |

### LUT · `lut`

Gives the picture the look of a colour table (a LUT) made in a grading program.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| LUT | the LUTs the show uses, then the LUT library | none | The table to use. **Load .cube file…** takes one from anywhere on the computer. |
| Amount | 0 to 100% | 100% | How far the picture goes towards the look. |

- The **LUT library** is the `LUTs` folder in the data folder of Xhape, and every show can pick from it. Xhape makes it the
  first time with a few looks of its own, in the folder `Xhape`. It is
  `%APPDATA%\app.xhape.desktop\LUTs` on Windows and `~/.local/share/app.xhape.desktop/LUTs` on Linux. **Open LUT folder** shows it: put your `.cube` files there,
  in folders if you like, and they appear in the list a few seconds later, each folder under its name. What you delete from
  it does not come back, and deleting the whole `LUTs` folder brings the first looks back.
- Xhape reads `.cube` files, with a cube of colours (`LUT_3D_SIZE`) or three curves (`LUT_1D_SIZE`), and their input range.
  A file that has both is refused. A cube of more than 65 points a side is brought down to 65.
- The LUT is applied to the picture as it is seen on a normal screen (sRGB). One made to convert a camera's log picture
  also works on a clip recorded that way.
- The show keeps the table itself, so the file can be moved or deleted and the show can go to another computer. Several
  effects can use the same one, a show holds up to 32, and one that no effect uses is let go the next time the show is
  opened.
- An effect preset remembers which LUT it used, not the table. In a show that does not have it the effect says **Missing
  LUT** and leaves the picture as it is until the same file is loaded, or another is chosen.

## Key

The keys take cover away from the picture, so what is below it shows. On the composition there is nothing below: what a
key clears is black on a screen, and transparent on a screen or an NDI or Spout output that is transparent.

Put a key in the stack of the clip, or of the layer to key everything that plays on it. A **Blur** in the same stack runs
before the key, and the colour effects run in the order of the stack.

### Chroma Key · `chromaKey`

Makes one colour transparent, like a green or blue screen behind a person.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #00ff00 | The colour to remove. Pick it from the picture with the dropper of the colour palette. |
| Tolerance | 0 to 100% | 40% | How different a colour can be and still go. Its light does not count, so a shadow on the screen goes too. |
| Softness | 0 to 100% | 8% | Width of the transition between what goes and what stays. |
| Spill | 0 to 100% | 10% | How far past the tolerance colours turn grey, which cleans the green light on the edges of a person. |

The defaults suit the pure green they start with. With the real colour of the screen picked, a **Tolerance** of 10 to 20%
is usually enough: raise it until the background is gone, then **Softness** until the edge looks natural.

### Luma Key · `lumaKey`

Makes the dark parts transparent, for example the black background of a clip, or the light ones.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Level | 0 to 100% | 10% | What is darker than this goes. |
| Softness | 0 to 100% | 10% | Width of the transition above the level. |
| Invert | on / off | off | The light parts go instead of the dark ones. |

The [Luma Key blend mode](vj-blend-modes.md) of a layer does something similar with no level to set.

## Silhouette

These follow the shape of what is not transparent: the people of a live input with
[People only](vj-generators.md#people-only), a text, a PNG, or a picture after a key. A picture that fills its frame has
no silhouette, so they do nothing to it, nor to a whole composition. They draw inside the frame of the picture: on a
clip that is its own frame, and on a group the whole composition.

### Neon Outline · `neonOutline`

A neon tube along the edge of the silhouette, with its light around it.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #00d5ff | The colour of the light. The core of the tube is nearly white. |
| Width | 0 to 100% | 15% | Width of the tube. |
| Glow | 0 to 100% | 50% | How strong the light around is. |
| Radius | 0 to 100% | 40% | How far the light reaches. |
| Picture | 0 to 100% | 100% | How much of the picture shows inside. At 0% only the neon is left. |

Added to a VJ show it already follows the music: the bass moves **Glow** between 20% and 100%, through an ordinary
[modulation](vj-mode.md#modulation) that you can change or remove with the "~" button. The sound is the one of
**Analysis source**; in silence the glow rests at 20%. On a clip of the timeline there is no modulation, and Glow stays
where it is set.

### Silhouette Trail · `silhouetteTrail`

Leaves the silhouette behind where it was, painted and fading, under the picture.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Length | 0.1 to 5 s | 1 s | How long a trail lasts. |
| Opacity | 0 to 100% | 80% | How strong the trail starts. |
| Colour | any colour | #ff2bd6 | What it is painted with. |
| Tint | 0 to 100% | 60% | How much it is painted. At 0% the trail keeps the colours of the picture. |
| Growth (per second) | 0.25 to 4 times | 1.2 | How much larger the trail gets, out of the middle of the picture, so somebody standing still has one too. At 1 it stays where it was. |

The trail starts empty when the clip is launched. A **Snapshot** of the composition is a single picture and has no trail. After a **Neon Outline** in the same stack, the trail is of the neon too.

## Distort

### Mirror · `mirror`

Folds one half of the picture onto the other.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Axis | Horizontal, Vertical, Both | Horizontal | Horizontal copies the left half onto the right, Vertical the top onto the bottom, Both the top left quarter onto the other three. |

### Zoom · `zoom`

Draws the picture larger or smaller about its centre. What falls outside the picture is transparent.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 25 to 800% | 100% | Size of the picture. 100% changes nothing. |

### Shift · `shift`

Moves the picture. What leaves one side comes back on the other.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Horizontal | -100 to 100% | 0% | Distance to the right, as a share of the picture's width. |
| Vertical | -100 to 100% | 0% | Distance down, as a share of its height. |

### Rotate · `rotate`

Turns the picture, still or spinning. The corners it leaves are transparent.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Angle | -180 to 180° | 0° | Fixed turn. |
| Spin (turns/cycle) | -4 to 4 | 0 | Turns added every cycle. Negative spins the other way. |
| Pace | | Free, 0.25 Hz, 4 beats | One cycle is `Spin` turns. |

### Kaleidoscope · `kaleidoscope`

Repeats a wedge of the picture round a point.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Segments | 2 to 32 | 6 | Number of wedges. |
| Rotation | -180 to 180° | 0° | Fixed turn of the wedges. |
| Spin (turns/cycle) | -4 to 4 | 0.25 | Turns added every cycle. |
| Horizontal | 0 to 100% | 50% | Centre of the pattern. |
| Vertical | 0 to 100% | 50% | Centre of the pattern. |
| Pace | | Free, 0.5 Hz, 4 beats | One cycle is `Spin` turns. |

### Polar · `polar`

Bends the picture from a rectangle into a disc.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 100% | How far it bends. |

### Wave Warp · `wave`

Ripples the picture with travelling waves.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amplitude | 0 to 25% | 3% | How far the picture is pushed, as a share of its size. |
| Waves | 0 to 32 | 4 | Number of waves across the picture. |
| Direction | Horizontal, Vertical, Both | Horizontal | Which way it waves. |
| Pace | | Free, 0.5 Hz, 1 beat | One cycle is one wave travelling by. |

### Twirl · `twirl`

Spins the picture about a point, most at the centre and not at all at the edge of the radius.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Angle | -1440 to 1440° | 180° | Turn at the centre. |
| Radius | 0 to 200% | 50% | Reach of the twirl, in picture heights. |
| Horizontal | 0 to 100% | 50% | Centre of the twirl. |
| Vertical | 0 to 100% | 50% | Centre of the twirl. |

### Bulge · `bulge`

Swells or pinches the picture round a point, like a fisheye.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | -100 to 100% | 50% | Positive swells, negative pinches. |
| Radius | 5 to 200% | 60% | Reach of the effect. |
| Horizontal | 0 to 100% | 50% | Centre of the bulge. |
| Vertical | 0 to 100% | 50% | Centre of the bulge. |

### Tile · `tile`

Repeats the picture in rows and columns.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Columns | 1 to 16 | 2 | Tiles across. |
| Rows | 1 to 16 | 2 | Tiles down. |
| Mirror alternate tiles | on / off | on | Turns every other tile over. |

### Pixelate · `pixelate`

Breaks the picture into big square pixels.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Cell size | 0 to 25% | 2% | Size of a cell, as a share of the picture's height. |

### Displace · `displace`

Pushes the picture about with drifting noise.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amplitude | 0 to 25% | 3% | How far the picture is pushed, as a share of its size. |
| Scale | 0.5 to 32 | 6 | Number of blobs of noise across the picture. |
| Pace | | Free, 0.5 Hz, 2 beats | One cycle is one step of the noise's drift. |

## Blur and edges

### Blur · `blur`

Softens the picture.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Radius | 0 to 100% | 10% | Share of the largest blur. |

### Radial Blur · `radialBlur`

Smears the picture round a point.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 30% | Strength of the smear. |
| Horizontal | 0 to 100% | 50% | Centre of the smear. |
| Vertical | 0 to 100% | 50% | Centre of the smear. |

### Zoom Blur · `zoomBlur`

Smears the picture along rays from a point.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 30% | Strength of the smear. |
| Horizontal | 0 to 100% | 50% | Centre of the rays. |
| Vertical | 0 to 100% | 50% | Centre of the rays. |

Blur, Radial Blur and Zoom Blur in one stack add up (two blurs combine to a little more than either, never past a full
blur).

## Glitch

### Shift Glitch · `shiftGlitch`

Shifts random bands of the picture sideways and now and then splits their colours. The bands change every cycle.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 15% | How far the bands shift. |
| Band height | 0.5 to 50% | 6% | Height of a band, as a share of the picture. |
| Probability | 0 to 100% | 35% | Chance that a band shifts in a cycle. |
| Pace | | Free, 8 Hz, 1/2 beat | One cycle is one new set of bands. |

### Twitch · `twitch`

Every cycle, with some probability, the picture jumps in position and size and flashes in light at random.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 50% | Size of the jump. |
| Probability | 0 to 100% | 50% | Chance of a jump in a cycle. |
| Pace | | Free, 4 Hz, 1/2 beat | One cycle is one chance to jump. |

### RGB Split · `rgbSplit`

Pulls the red and the blue of the picture apart.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 30% | How far apart. |
| Angle | -180 to 180° | 0° | Direction of the split. |
| Animate | on / off | off | Turns the direction one full turn every cycle. |
| Pace | | Free, 0.5 Hz, 4 beats | Used while Animate is on. |

## Stylise

### Posterize · `posterize`

Cuts every colour to a few steps.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Levels | 2 to 32 | 4 | Steps per colour. |

### Threshold · `threshold`

Turns the picture into two colours.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Level | 0 to 100% | 50% | Greys below it become Dark, above it Light. |
| Softness | 0 to 100% | 5% | Width of the transition between the two. |
| Dark | any colour | #000000 | Colour of the dark side. |
| Light | any colour | #ffffff | Colour of the light side. |

### Edge Detect · `edgeDetect`

Draws the outlines of the picture.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Strength | 0 to 8 | 1 | How bright the edges are. |
| Mode | Edges, Glow | Edges | Edges shows only the edges, light on black. Glow adds them to the picture. |

### Vignette · `vignette`

Darkens the corners of the picture.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 60% | How dark the corners get. |
| Softness | 0 to 100% | 50% | How gradual the fall-off is. |
| Roundness | 0 to 100% | 50% | 0% follows the frame, 100% is an ellipse. |

### Film Grain · `noise`

Adds noise, still or moving.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Amount | 0 to 100% | 25% | Strength of the noise. |
| Grain size | 0 to 100% | 10% | How coarse the grain is. |
| Animated | on / off | on | The grain changes about 24 times a second. Off keeps it still. |

### Scanlines · `scanlines`

Dark lines across the picture, like a monitor.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Lines | 2 to 540 | 120 | Number of lines. |
| Intensity | 0 to 100% | 50% | How dark the lines are. |
| Pace | | Free, 0 Hz, 4 beats | Scrolls the lines by one line spacing a cycle. 0 Hz keeps them still. |

## Time

### Strobe · `strobe`

Flashes the picture or blacks it out in time.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Colour | any colour | #ffffff | The flash colour. |
| On time | 2 to 100% | 25% | Share of each cycle that the strobe is on. |
| Mode | Flash, Blackout | Flash | Flash shows the colour, Blackout shows black. |
| Pace | | Free, 4 Hz, 1/2 beat | One cycle is one flash. |

### Pulse · `pulse`

Hits the picture on every beat: it jumps larger, flashes and smears outwards from its centre, then settles back before the
next one. One setting drives the three.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Strength | 0 to 100% | 50% | How hard it hits. At 100% the picture grows by 30%, doubles its light and takes a Zoom Blur of 60%. 0 changes nothing. |
| Pace | | Beats, 2 Hz, 1 beat | One cycle is one hit, and the picture takes the whole cycle to settle back. |

A Cycle of 1/2 beat hits twice a beat, and 4 beats once a bar of 4/4.

### Slide · `slide`

Scrolls the picture without stopping.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Horizontal | -400 to 400% | 25% | Distance scrolled to the right every cycle, as a share of the picture's width. |
| Vertical | -400 to 400% | 0% | Distance scrolled down every cycle. |
| Wrap around | on / off | on | On, what leaves one side comes back on the other. Off leaves the rest transparent. |
| Pace | | Free, 1 Hz, 4 beats | One cycle is one scroll by the distances above. |

### Roll · `roll`

Rolls the picture like a TV out of vertical hold.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Jitter | 0 to 100% | 20% | How much the lines shake. |
| Pace | | Free, 0.3 Hz, 4 beats | One cycle is one roll of the picture. |

## Feedback (composition only)

These three only exist on the composition's stack and are tagged *Composition* in the browser. Dropping one on a clip
or a layer is refused; double clicking one adds it to the composition and opens that tab. They remember the frames
before: each output window keeps its own history, so two screens show two independent tunnels that start from black when
the window opens. The history is forgotten when the composition changes size and when the stack is empty or bypassed.

Their strength settings are counted per 1/60 of a second and their movements per second, so a result looks the same at 30
and at 120 frames a second.

### Feedback · `feedback`

Draws the last frame again, zoomed and turned: tunnels and spirals.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Feedback (per 1/60 s) | 0 to 100% | 60% | Share of the old frame kept every 1/60 s. 0 is no effect. |
| Zoom (per 1/60 s) | 0.5 to 2 times | 1.02 | How much larger the old frame is drawn each time. Above 1 grows out of the middle, below 1 shrinks into it. |
| Rotate | -180 to 180°/s | 0 | Turns the old frame. |
| Drift horizontal | -100 to 100%/s | 0 | Moves the old frame right, as a share of its width a second. |
| Drift vertical | -100 to 100%/s | 0 | Moves the old frame down. |
| Hue drift | -180 to 180°/s | 0 | Turns the colours of the old frame. |
| Blend | Mix, Add, Lighten | Mix | Mix goes the Feedback share of the way to the old frame. Add adds the old frame times Feedback. Lighten keeps the lighter of the new frame and the old one times Feedback. |

### Trails · `trails`

Leaves a fading trail behind whatever moves.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Persistence (per 1/60 s) | 0 to 100% | 90% | Share of the previous output kept every 1/60 s. 0 is no effect. |
| Mode | Blend, Lighten, Add | Blend | Blend averages the new frame and the trail (never brighter). Lighten keeps the lighter of the two. Add adds the trail to the new frame. |

### Bloom · `bloom`

Spreads a glow around what is bright.

| Setting | Range | Default | Does |
| --- | --- | --- | --- |
| Threshold | 0 to 100% | 60% | Only what is brighter than this glows. |
| Intensity | 0 to 400% | 100% | How strongly the glow is added back. |
| Radius | 0 to 100% | 50% | How far the glow spreads. |

### Order on the composition

On the composition the effects keep the order of the stack within three groups, and the groups run in this order: the
history effects (Feedback, Trails), then every other effect, then Bloom. A Bloom is always the last thing to touch the
picture, and at most two Blooms count. A Feedback draws what the viewer saw, less its Bloom, so a glow does not pile up
into white.

## About the monitor

The Output panel in the editor draws the effects on the GPU, as the screens do, in a smaller picture, so fine noise and
one-pixel edges can differ a little from them. On a computer where that is not possible it draws them on the CPU, with a
lighter blur. The screens are the truth.
