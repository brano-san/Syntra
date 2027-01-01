# Scrolling

Every scrollable area in Syntra uses one mechanism, `crates/syntra-ui/src/scroll.rs`. A screen supplies its content size, its viewport size and the wheel event. Physics, distances, limits and frame requests live in the module.

## Parts

| Type | Role |
| --- | --- |
| `Wheel` | One input event in logical notches with its axis, the system wheel setting and the display scale. Chooses a `Feel` |
| `Feel` | `Notch` for a wheel detent, `Fine` for a fractional high resolution wheel, `Direct` for a touchpad that reports its own movement |
| `Glide` | The remaining distance, the speed and the time of the last step. Works with any position type |
| `Scroller` | An offset with limits and a `Glide`. Used by lists, windows and panels |

The conversation and the message editor keep their own position types. The conversation stores a text anchor and virtualizes blocks with unknown heights, the editor lays out a window of a long draft. Both use `Glide` directly, so the movement is the same.

A draft that does not fit its field leaves the column under the expand button free for its full height. A draft that fits wraps around the button in its top rows only. A cutout that followed the scroll offset would wrap the visible lines again on every frame. The editor keeps its text layout until the movement ends.

To make a new area scroll, keep a `Scroller` in its state, pass wheel events to `wheel`, call `frame(ui, content, view)` while drawing and subtract the returned offset. `rows` gives the visible range of a list with equal rows. `jump` places the offset at once for a scrollbar, a search result or a restored position. `nudge` and `page` animate keyboard steps.

## Movement

`Glide` is a critically damped spring solved in closed form. A wheel event adds distance to the target and leaves the current speed alone, so a series of events becomes one movement. The speed never points away from a target by more than half of the spring's pace, which limits the turn after a reversal to a few pixels.

| Parameter | Value | Effect |
| --- | ---: | --- |
| Notch distance | 3 lines × 22 logical px = 66 | Follows `SPI_GETWHEELSCROLLLINES` in Windows, at most 90% of the viewport |
| Horizontal notch | 3 × 19 = 57 | Follows `SPI_GETWHEELSCROLLCHARS` |
| `NOTCH_RESPONSE` | 36 1/s | Half of a notch in about 40 ms, 90% in 100 ms, rest after 200 ms |
| `FINE_RESPONSE` | 72 1/s | Twice as fast, because fractional events already form a movement |
| `LEAD` | 10 ms | The first frame after an event already shows movement |
| `STALL` | 50 ms | Longest time step after a slow frame |
| `ABSENCE` | 0.5 s | Distance left from before a longer pause is dropped |
| `REST` | 0.5 px | The movement ends when less remains |

The position after a given time is the same at 30 to 240 Hz. Painted offsets are whole physical pixels. Glyph rows are rounded to pixels by the renderer while rectangles are not, so a fractional offset would shake text against its background.

## Choice of curve

The simulation used 66 px notches at 240 Hz. Ripple is the variation of speed during 20 notches per second.

| Curve | 50% / 90% / end, ms | Ripple | Largest speed jump, px/s |
| --- | ---: | ---: | ---: |
| Exponential, 22 1/s, the previous conversation | 17 / 92 / 229 | 100% | 1321 |
| Exponential, 32 1/s, the previous worker list | 8 / 58 / 154 | 144% | 1906 |
| 150 ms ease-out restarted by each event | 25 / 75 / 121 | 189% | 2492 |
| Spring, 32 1/s | 46 / 112 / 229 | 27% | 144 |
| Spring, 36 1/s, chosen | 38 / 100 / 200 | 33% | 183 |
| Spring, 45 1/s | 29 / 79 / 158 | 49% | |
| Spring, 64 1/s | 17 / 54 / 108 | 90% | |

An exponential starts with its highest speed, so every notch is a visible kick. A restarted ease-out drops to zero speed between events. A softer spring is smoother but lags behind the finger, a stiffer one shows single notches again.

## Input

- A touchpad event (`IMDT_TOUCHPAD` in Windows, pixel deltas in Linux) moves the content by its exact distance without animation. The driver already supplies inertia.
- A touchpad or scrollbar movement against a running glide stops it. In the same direction the remaining distance is kept.
- Scrollbar dragging, Home, End, search results, restored positions and jumps to the latest message are immediate.
- Middle-button autoscroll, selection at an edge and dragging near an edge are continuous movements with their own speed. They cancel a glide.
- Shift with the wheel and a tilt wheel scroll sideways. Vertical areas ignore the small sideways component of a touchpad gesture.
- A nested listing takes the wheel until it reaches its end. While the conversation is already gliding it keeps the wheel, so a listing that passes under the pointer does not catch it.
- The wheel over the image gallery changes the zoom, over a tab strip it changes the tab.
- "Reduce motion" applies the whole distance in the next frame.

## Frames

A moving `Glide` asks for the next frame through `ui.animate()`. There is no timer. When it ends, requests stop. A wheel event that cannot move anything, for example at the end of a list, requests no frame. In the conversation only the scrolled pane is laid out again, the other panes reuse their drawing. A glide belongs to the state of its area, so closing a window or opening another page drops it, and switching chats leaves the other chat in place.

## Measurements

Measured on 1 January 2027 in Windows 11 with optimized builds of the same commit before and after the change, a 1080p window and a 239 Hz display. The recording of the same wheel sequence was compared frame by frame.

| Wheel sequence | Before | After |
| --- | ---: | ---: |
| Settings, largest step between frames | 34 px | 16 px |
| Settings, frames with movement | 18 | 210 |
| Conversation, first step of a series | 39 px | 2 to 3 px |
| Conversation, largest step between frames | 39 px | 17 px |

| Cost per frame while scrolling | Before | After |
| --- | ---: | ---: |
| Settings, allocations | 210.7 (25.5 KiB) | 208.6 (23.8 KiB) |
| Conversation with 1 million messages, allocations | 175.9 (13.8 KiB) | 175.9 (13.8 KiB) |
| Four streaming panes, allocations | 485.8 (126.9 KiB) | 485.9 (126.9 KiB) |
| Draft of 32 KB in the message field, preparation | 0.86 to 1.00 ms | 0.07 ms, 0.63 ms for the first frame |
| Settings in the running app, preparation p95 / max | 0.95 / 1.57 ms | 0.45 / 0.76 ms |
| Settings in the running app, wheel event to submitted frame, max | 4.96 ms | 4.37 ms |
| Conversation in the running app, preparation p95 / max | 0.86 / 1.80 ms | 0.78 / 1.39 ms |

Settings draw about 47 more frames at 240 Hz after the last notch, which is the 0.2 s of movement, and then none. The benchmark is `crates/syntra/tests/redesign_perf/wheel.rs`.

A real precision touchpad, a high resolution wheel and a native Linux window with a touchpad have not been checked. Their input is covered by tests with synthetic events only.
