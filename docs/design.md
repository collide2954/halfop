# Design rules

These rules hold for each screen of Halfop. The tests in `crates/halfop-window/src/design.rs` check the rules that a
program can measure, and CI compares each screen with its approved picture. A screen that breaks a rule is a bug.

The model is an old and dense IRC client in a current GNOME window. It has one row for each message, aligned columns, and
the grays of `libadwaita`.

## Space

All margins and gaps are 0, 1, 2, 3, 6, 12, 18 or 24 pixels.

| Pixels | Use |
|:--|:--|
| 1 | Above and below a message, and each line that divides two areas |
| 3 | Above and below a row in a list |
| 6 | Between parts that belong together, such as a name and its count |
| 12 | Between an edge and its content, and between columns |
| 18 | Between groups |
| 24 | Around a form |

The texts in one column start at the same place. This holds across areas, so the message field starts where the messages
start.

## Text

- There are two sizes. One is the size of the desktop, and the other is 0.9 of it, for times and counts.
- There are two weights: normal, and 600 for names, headings and unread chats.
- Messages use the font of the desktop. Numbers in a column have equal widths.
- A field has a name and never an explanation.
- A link appears without `https://`, and a long one loses its middle. The name of the site always stays whole.

## Color

- The window is gray. Color belongs to people, and to the one accent color of the desktop.
- The accent marks what needs the user, such as a mention, the start of new messages, a link, or the main button of a
  form.
- Text has two grays: `--text`, and `--quiet` for times, topics and events. No text is transparent, because its
  contrast would change with its background.
- Text has a contrast of at least 4.5:1 on its own background, which can be the tint of a mention. With the high
  contrast of the desktop, it has 7:1.
- Color never carries a fact alone. An unread chat is also bold, and an error says what is wrong.

## Areas

- One line of 1 pixel divides two areas. There are no boxes, shadows or gradients around content.
- Only buttons, fields and dialogs have rounded corners.
- A control is there only when it works. Each problem comes with the action that solves it.
- Nothing moves when a field or a row appears. A window with a form grows with it.
- Icons come from GNOME, in one style. A button with an icon has a name for screen readers and a tooltip.

## States

Each area has a design for each of its states.

| Area | Empty | Loading | Offline or wrong |
|:--|:--|:--|:--|
| Window | The form for a network | Nothing for one second, then "Starting…" | The reason and one button, in a small window |
| List of chats | Not possible | Networks at once, chats when they are known | The name is gray |
| Messages | "No messages yet" | Nothing, because the answer takes less than a frame | The messages stay, and one line above them has the reason and one button |
| Members | The area and its button are hidden | The last list | The area and its button are hidden |
| Form | The button is off until the form is complete | The button is off, and the form stays readable | The reason is under the fields |

## Motion

Areas move for 120 ms, and lists appear over 80 ms. New messages, text and the selection never move. The setting of the
desktop turns all motion off.

## Before a screen is finished

1. Look at it at 1000, 700 and 360 pixels, in light, in dark and with high contrast.
2. Look at each state in the table.
3. Use it with the keyboard alone.
4. Remove each part that carries no fact and no action.
5. Compare it with the other screens. The same thing looks the same everywhere.
