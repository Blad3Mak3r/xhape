# Editing the timeline

The editor works on clips, notes, MIDI events, OSC events and DMX scenes (the operator's orders are moved one by one).
Everything below is one step of undo, however many items it touches.

## Selecting several items

| Gesture | Does |
| --- | --- |
| Click | Selects one item. |
| Ctrl/Cmd+click | Adds the item to the selection, or takes it out. |
| Shift+click | Selects every item of that track from the last one you selected to this one. |
| Drag on an empty part of the lanes | Selects what the box touches, on any track. Hold Ctrl/Cmd or Shift to add to the selection. |
| Ctrl/Cmd+A | Selects every item of the active timeline. |
| Click outside the selection | Clears it: on another item, which is then the only one selected, on an empty part of the lanes or under the track names. |
| Esc | Clears the selection. |

The Inspector shows "N items selected" while two or more are.

## Moving and deleting

Drag any selected item and the whole selection moves by the same number of frames. Snapping follows the item you hold
(see the Snap control); Alt turns it the other way for that drag. The group stops together at the start of the
timeline, so the items keep their distances. The arrow keys nudge the group by a frame, Shift by 25 frames.
Delete removes the selection.

Drag up or down to take an item to another track of the same kind: a clip to another audio or video track, a message to
another MIDI track. The outline shows where it lands. Below the last track it goes to a new one, with the same name and
output. With several selected, the ones of that kind keep the distance between their tracks and the rest only move in
time. An audio or video track left with no clip goes away, and undo brings it back.

Right-click a clip for all it can do where the pointer is: split it there, make it start or end there, add a point to its
curve, or fade. The place follows the Snap control. The same menu duplicates the clip (the copy starts where it ends),
cuts, copies, renames or deletes it, and holds the actions of its track. A video clip can have a name of its own too, from the
menu or the Inspector.

## Copying and pasting

**Ctrl/Cmd+C** copies the selection, **Ctrl/Cmd+X** cuts it, and **Ctrl/Cmd+V** pastes it with its first item at the playhead. They
are in the Edit menu too, and **Paste here** in the menu of an empty part of a lane pastes at the pointer. The items keep
their distances, their fades and their curves, and what is pasted is left selected.

Each item goes back to its own track. When that track is not there, because it was cut empty or you are on another
timeline, it goes to one of the same kind and name, or its track is created again. What you copy can be pasted in the same
show, on timelines with the same frame rate. Orders of the voice operator are not copied.

## Crossfades

When you move, trim, paste or drop a clip so that it starts before the clip under it on the same track ends, the two cross: one sound
falls while the other rises, as long as the overlap. The picture of the later video fades in over the other, which stays whole.

A crossfade is made of ordinary [fades](#fades), so you can bend it or change it. It follows the overlap when you move or
trim one of the clips again, and goes away when they no longer touch. A fade you changed, or points you drew there, stay
as you left them. A clip that lies whole inside another does not cross.

## Place, size and rotation of a video

The **Horizontal position**, **Vertical position**, **Size** and **Rotation** of a video clip are fields of the Inspector:
100 % of position is the whole width or height of the composition, right and up are positive, and the size and the
rotation are about the centre of the picture. What a clip leaves free shows the tracks below.

To move a picture, draw a curve. **Curve on the picture**, in the Inspector and in the right-click menu of a video clip,
chooses the curve you see over the pictures of the video clips: the opacity, or one of those four, whose name shows beside that of the clip.
It is drawn and edited like the opacity (double-click to add a point, drag it, bend the line, or right-click it to type
its value). With more than one point the field of the Inspector says that it follows its curve; removing the curve gives
the field back. **Copy curves** takes these along too, so a movement can go from one clip to others.

## Text

**Add text here**, in the right-click menu of a video track, puts a text of five seconds there; **Add text** in the menu
of an empty part of the timeline or of the headers puts one at the playhead. When the track has no room, the text goes on a track of texts
above the videos, which is made the first time, so it is seen over them. Write the text in the Inspector, and choose its
font, size, colour and alignment there.

**Entrance** and **Exit** bring the text in at the start of the clip and take it away at its end, in the time of **In and
out time**, and **Motion** moves it in between, on the beats of the tempo of the timeline. **Animate by** says whether letters, words, lines
or the whole text move. A text is a clip like the others: drag it and its edges, copy it, split it, draw its opacity, and place it with
[position, size and rotation](#place-size-and-rotation-of-a-video). It has no sound and no speed, and it does not cross
with its neighbours: where it lies over a video of the same track, the video goes on under it. Live lists it as a cue.

## Effects on a clip

**Effects**, in the Inspector of a video or text clip, adds effects to its picture, up to 16. They apply from the top down;
each can be skipped (the eye), moved up or down and removed, and its settings are under its name. Drag a slider to see
the change at once in the output, type the number beside it, or double-click the slider to put it back. The timeline shows how many effects
a clip has beside its name (`fx 2`). Effects that move by themselves follow a rate of their own or, with
**Sync** in **Beats**, the tempo of the timeline. The effects keep still while the show is stopped, and copying or splitting a clip takes them along.

[Effects](vj-effects.md) says what each one does. A clip of the timeline does not take Graph or LUT, nor the ones that work on the whole
composition (Feedback, Trails and Bloom).

## Speed

**Speed** in the Inspector plays an audio or video clip slower or faster, from 25 to 400 %. The clip goes on playing the
same stretch of its file, so it gets longer or shorter, and its curves stay over the same places. The pitch of the
sound does not change. To fit a clip to a length, hold **Ctrl** and drag one of its ends: the other stays where it is.
The clip shows its speed beside its name, and the tempo of a song is the one you hear.

The sound at a new speed is worked out the first time it is played, which takes a moment for a long song.

## Even volume

The **Gain** of a clip, in the Inspector, goes from -60 to +24 dB; a number beyond that becomes the nearest limit.

**Even out volume**, in the right-click menu of an audio or video clip, sets the volume of the clips that are selected
so that they sound equally loud. **Edit > Even out all volumes** does it for every clip of the timeline that is not
on a locked track. Each clip is measured as it is heard (its loudness in LUFS, over the part of the file it plays, without
the silences) and gets a volume that takes it to -16 LUFS. When one would go over -1 dB at its highest peak, all go to a
lower level together, down to -23 LUFS, so that they stay alike and none distorts. Only the volume in the Inspector
changes, in one step of undo: curves and faders stay as they are.

## Solo and lock

Each track header has a mute button and, beside it, a solo button. With one or more tracks in **solo**, only those play:
the other songs and videos are silent and hidden, and the other MIDI, OSC, DMX and voice tracks send nothing. Notes are
always shown. A track that is both muted and in solo stays muted. The lanes that do not play are dimmed, Live shows their
cues as muted, and the show check warns while a track is in solo, so that it is not left on by mistake.

**Lock track**, in the right-click menu of a track or of what is on it, keeps everything on the track as it is: nothing
on it can be moved, trimmed, changed, pasted over or deleted, not even by ripple, and the track cannot be deleted. Its
items can still be looked at and copied, and the track can be muted, put in solo, renamed and turned up or down. A
padlock in its header shows that it is locked; click it to unlock. An edit that would change a locked track is refused as
a whole and the status bar says why.

Both are saved with the project.

## Ripple

Ripple editing makes the later items follow an edit. Choose the mode with the Ripple control in the timeline bar
(next to Snap), the Edit menu, or Alt+P, which steps through the modes:

- **Off**: only the selected items change.
- **Per track**: on each track the edit touches, the items after it move by the same amount. Deleting a clip closes
  up the room it took; moving one by some frames shifts what follows it by the same frames.
- **All tracks**: the same, on every track, from the first selected item on.

With **Per track**, an item that goes to another track leaves what comes after it where it is.

The mode is remembered on this computer.

## Several timelines, their rate and their start

A show holds one or more timelines, one for each song or act, as tabs over the tracks. The **Timeline** menu adds,
renames, moves and deletes them, and **Ctrl/Cmd+Page Up** and **Ctrl/Cmd+Page Down** go to the one before and after.
Only one plays at a time, so you stop the show to change to another.

Each timeline has its own frame rate (24, 25, 29.97 drop-frame or 30) and start timecode. Choose the timeline and set
them in **Preferences > Project**. A new rate keeps what the start reads, and moves the clips and the events in time:
their positions are frame counts. Both changes can be undone, and neither can be made while the show plays.

## Markers, regions and the tempo map

Under the ruler is a lane for markers, regions and tempo changes. Everything in it is one step of undo and is kept in
order by the backend, which also names new ones (Marker 1, Region 2, ...), refuses a blank name and keeps each tempo change
on a bar.

- **Markers** are named points. **M** (or Transport > Add marker at playhead) adds one at the playhead; drag it to move
  it, double-click it to rename, right-click for its colour and Delete, and press Delete when it is picked.
  **Alt+Left** and **Alt+Right** go to the previous and next marker (Transport menu too). Markers and the edges of regions
  are targets of the magnet (Snap > Markers and regions) and have a dashed line across the tracks.
- **Regions** are named stretches. Drag in the empty lane to draw one, or select some clips or notes and press **R**
  (Transport > Region from selection) to cover them. Drag a region to move it, drag its edges to resize it, double-click to
  rename. Regions are only marked and navigated for now: Xhape has no loop playback, so a region does not loop.
- **Tempo changes** start a new tempo and time signature from a bar. The tempo bar holds the first point (BPM, beats per bar
  and the note a beat is); **+ Change** or the lane's context menu adds a change at the bar nearest the playhead (or where
  you right-clicked), with the tempo in force there. Pick a change to edit its BPM and signature or delete it, and drag it to
  another bar. Set the ruler to **Bars** (the project keeps it) to count bars and beats across the changes; the grid, the snap (Beat and Bar steps
  too) and the metronome follow the same map, also after a seek, and the MIDI clock out follows its tempo.

The Live view shows markers and regions as a map of the show (see [Live](./timecode-signals.md)).

## Volume and opacity curves

Select a clip and its curves show as thin lines, each over its own part of the clip and in the colour of the track (green
when it has none). What is under a curve is darkened,
so that it stands out over the picture or the waveform:

| Clip | Curve | Where |
| --- | --- | --- |
| Audio | Volume, from silence to +6 dB | The whole clip. |
| Video | Opacity, 0 to 100% | Over the picture (the whole clip when the video has no sound). |
| Video | Volume of the video's sound | Over the waveform under the picture. |

| Gesture | Does |
| --- | --- |
| Double-click a selected clip | Adds a point there, to the curve of that part of the clip. |
| Drag a point | Moves it, between its neighbours. A tag beside it shows its value, in dB or %. Alt turns snapping the other way. |
| Double-click a point | Removes it. |
| Click a point | Chooses it: it turns solid and shows the handles that bend the curve on both sides of it. |
| Arrow keys, with a point chosen | Left and Right move it a frame (25 with Shift). Up and Down change its value by 1 dB or 5%. |
| Ctrl/Cmd+click a point | Adds it to the points chosen on that curve, or takes it out. Shift+click chooses all up to it, and Ctrl/Cmd+A, with a point chosen, all of the curve. |
| Drag one of several points chosen | Moves them together, keeping their distances. The arrow keys do too. |
| Delete, with points chosen | Removes the points, not the clip. Esc lets go of the points first, then of the clip. |
| Drag a handle | Bends that stretch of the curve. Each handle belongs to a point and goes with it when you move it. |
| Double-click a handle | Makes that stretch straight again. |
| Right-click a point | Types its exact value, sets it to full or to nothing, moves it to the playhead, chooses how the curve goes to the next point (straight, smooth, fast, slow or hold), or removes it. |
| Right-click a clip | Adds a point where the pointer is, fades in up to there or out from there, or removes a whole curve. |

**Copy curves** in the menu of a clip keeps its curves, and **Paste curves** in the menu of another gives them to every clip
selected. They are counted from the start of the clip, and a fade out goes to its end. A song takes only the volume.

The curves multiply the track's fader. Points belong to the media, so they stay in place on it when
you move, trim or split the clip. The Inspector has a button to remove each curve.

## Fades

A fade is part of the curve. Select a clip: each of its lines has a ring at both ends. Drag the left one in for a fade
in, the right one for a fade out. That adds two ordinary points: one on the edge of the clip, silent or clear, and one
where the curve is whole again; a tag shows how long the fade lasts while you drag. Drag that second point to make the fade longer or shorter, and its handles to bend it.
Double-click it to take the fade away. **Fade in up to here** and **Fade out from here**, in the menu of the clip, make a fade or
change the one that is there, which keeps its shape.

On a video clip the fade of the picture takes the sound along, unless the sound already has a fade at that end. From
there each one is edited on its own; drag a ring of the sound's line to fade only the sound.

When you trim a clip, its fades go with the edge and last as long as they did. The fades of projects made before are
turned into points when the project is opened. A clip whose file is offline and that plays to the end of it keeps
fading as it did, and shows its points once the file is found.

## Collapsing tracks

The arrow at the start of a track's header collapses it to a thin row with its name and its mute button, so more tracks
fit on the screen. Right-click a header, or the empty space under the tracks, to collapse or expand all of them at once.

A collapsed track plays exactly as before. Its clips can still be selected, moved, split and deleted; to trim them or
change their fades and curves, expand the track. What is collapsed is saved with the project.

## Zoom to fit

The button beside the zoom controls, View > Zoom to fit, or Ctrl/Cmd+0 zooms and scrolls so that the selected items
fill the view. With nothing selected it fits the whole active timeline.

## Zoom with the wheel

Turn the wheel over the ruler, the markers or the loops to zoom around the pointer. Over the tracks and their headers the
wheel scrolls, and Ctrl/Cmd+wheel zooms. Shift+wheel scrolls sideways anywhere on the timeline.

## Zoom and long shows

Only the items near the screen are drawn, so a timeline with thousands of notes stays smooth when you scroll and zoom.
An item you are dragging or have selected always stays.

## Using it without the mouse

**Up** and **Down** choose a track, and **Mod+Left** and **Mod+Right** go from item to item on it: with nothing selected they
start from the playhead. The timeline scrolls to show what they select, and the other keys (nudge, split, delete) act on it.
**Tab** goes from control to control; a thin outline shows where it is, and **Return** or **Space** presses it.

## Keyboard shortcuts

Every key of the timeline can be changed in **Preferences > Application > Shortcuts** (Ctrl/Cmd+,). Click the keys of
an action and press the new combination (Esc cancels). **Clear** (the cross) leaves an action without a key, **Reset** (the circular arrow) gives it back
its default, and **Reset all** restores every default. A key that another action already uses is refused, with the name
of that action: clear or change that one first. If you had given an action a key that a later version uses by default for
another, yours stays and the new action starts without that key. The menus and tooltips always show the keys in use.

The changes are kept on this computer, not in the project. They apply to a timeline show; a VJ show keeps Resolume's
shortcuts. `Mod` below is Ctrl, or Cmd on macOS. Keys marked *editor* only work in the Edit view, and keys marked *lock*
are refused while the show is locked.

| Group | Action | Default |
| --- | --- | --- |
| Transport | Play / pause | Space |
| Transport | Stop and go to start | Home |
| Transport | One frame back / forward | Left / Right |
| Transport | One second back / forward | Shift+Left / Shift+Right |
| Transport | Panic | Mod+Shift+P |
| Project | New, Open, Close (*lock*) | Mod+N, Mod+O, Mod+W |
| Project | Save, Save as | Mod+S, Mod+Shift+S |
| Project | Open Preferences | Mod+, |
| Project | Add audio (*lock*) | I |
| Edit | Undo (*lock*) | Mod+Z |
| Edit | Redo (*lock*) | Mod+Shift+Z, Mod+Y |
| Edit | Cut, paste at playhead (*lock*, *editor*) | Mod+X, Mod+V |
| Edit | Copy (*editor*) | Mod+C |
| Edit | Select all (*editor*) | Mod+A |
| Edit | Delete selection (*lock*) | Delete, Backspace |
| Edit | Deselect | Esc |
| Edit | Select the previous / next item of the track (*editor*) | Mod+Left / Mod+Right |
| Edit | Select the track above / below (*editor*) | Up / Down |
| Edit | Split clip at playhead (*editor*) | S |
| Edit | Add note (*editor*) | N |
| Edit | Rename track (*editor*) | F2 |
| Edit | Snap on / off (*editor*) | G |
| Edit | Change ripple mode (*editor*) | Alt+P |
| Timeline | Add marker, add region from selection (*editor*) | M, R |
| Timeline | Previous / next marker (*editor*) | Alt+Left / Alt+Right |
| Timeline | Previous / next timeline (*lock*) | Mod+PageUp / Mod+PageDown |
| View | Edit view (*lock*), Live view | Mod+1, Mod+2 |
| View | Zoom in, zoom out | Mod+=, Mod+- |
| View | Zoom to fit (*editor*) | Mod+0 |
| View | Show / hide Inspector | Mod+B |
