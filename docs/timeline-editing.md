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
| Esc | Clears the selection. |

The Inspector shows "N items selected" while two or more are.

## Moving and deleting

Drag any selected item and the whole selection moves by the same number of frames. Snapping follows the item you hold
(see the Snap control); Alt turns it the other way for that drag. The group stops together at the start of the
timeline, so the items keep their distances. The arrow keys nudge the group by a frame, Shift by 25 frames.
Delete removes the selection.

Right-click a clip for all it can do where the pointer is: split it there, make it start or end there, add a point to its
curve, or fade. The place follows the Snap control. The same menu duplicates the clip (the copy starts where it ends),
renames or deletes it, and holds the actions of its track.

## Ripple

Ripple editing makes the later items follow an edit. Choose the mode with the Ripple control in the timeline bar
(next to Snap), the Edit menu, or Alt+P, which steps through the modes:

- **Off**: only the selected items change.
- **Per track**: on each track the edit touches, the items after it move by the same amount. Deleting a clip closes
  up the room it took; moving one by some frames shifts what follows it by the same frames.
- **All tracks**: the same, on every track, from the first selected item on.

The mode is remembered on this computer.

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

Markers and regions are shown in the editor only; the Live view does not show them yet.

## Volume and opacity curves

Select a clip and its curves show as thin lines, each over its own part of the clip. What is under a curve is darkened,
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
| Delete, with a point chosen | Removes the point, not the clip. Esc lets go of the point first, then of the clip. |
| Drag a handle | Bends that stretch of the curve. Each handle belongs to a point and goes with it when you move it. |
| Double-click a handle | Makes that stretch straight again. |
| Right-click a point | Types its exact value, sets it to full or to nothing, moves it to the playhead, chooses how the curve goes to the next point (straight, smooth, fast, slow or hold), or removes it. |
| Right-click a clip | Adds a point where the pointer is, fades in up to there or out from there, or removes a whole curve. |

The curves multiply the track's fader. Points belong to the media, so they stay in place on it when
you move, trim or split the clip. The Inspector has a button to remove each curve.

## Fades

A fade is part of the curve. Select a clip: each of its lines has a ring at both ends. Drag the left one in for a fade
in, the right one for a fade out. That adds two ordinary points: one on the edge of the clip, silent or clear, and one
where the curve is whole again; a tag shows how long the fade lasts while you drag. Drag that second point to make the fade longer or shorter, and its handles to bend it.
Double-click it to take the fade away.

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

Every key of the timeline can be changed in **Preferences > Application > Keyboard shortcuts** (Ctrl/Cmd+,). Click the keys of
an action and press the new combination (Esc cancels). **Clear** leaves an action without a key, **Reset** gives it back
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
