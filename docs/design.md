# Design rules

These rules hold for each screen of Halfop. The tests in `crates/halfop-window/src/design.rs` check the rules that a
program can measure, and CI compares each screen with its approved picture. A screen that breaks a rule is a bug.

The model is a dense IRC client in a current GNOME window. It has one row for each message, one left edge, and the grays
and shapes of `libadwaita`. What other GNOME apps already have, such as the shape of a row or a field, stays as it is there.
The places of the lists and the chat come from Fractal and Dino, two chat apps for GNOME. The rows with time, nick and
text come from Halloy and Textual, two IRC clients. The settings and their pages work as in the settings of GNOME.

## Space

The sizes and gaps come from `libadwaita`. A form has its rows and its page, a problem has its banner or its status page, and
both lists have its sidebar rows, which are 36 pixels high with a gap of 2. No rule of Halfop changes them.

Only a conversation has spaces of its own, because the library has no list of messages. These are 0, 1, 2, 6, 12, 18 or 24
pixels.

| Pixels | Use |
|:--|:--|
| 1 | Above and below a message, and each line that divides two areas |
| 6 | Between parts that belong together, and above the messages of another person |
| 12 | Between an edge and its content, and between columns |
| 18 | Above a day |
| 24 | From the edge of a conversation to its text |

A conversation has one left edge. The name of the chat, times, days and the message field start there, 24 pixels from the
side. A message has its time at that edge, then the nick, and then the text, each in a column of its own. The time is there
only when the minute changes. The message field starts with the nick of the user, and the text follows directly.

A narrow window has no space for three columns, so there the nick stands above the text.
It also starts without the list of members. A wide window shows this list as the user left it there, whatever happened in a
narrow window in between.

A day and the word "New" stand in the middle of their line.

A conversation has the full width of its area. A short one stands at the bottom, directly above the message field.

## Text

- There are two sizes. One is the size of the desktop, and the other is 0.82 of it, for times, counts, days
  and the headings of lists. `libadwaita` has the same two.
- There are two weights: normal, and 600 for names, headings and unread chats.
- Messages use the font of the desktop. Numbers in a column have equal widths.
- A heading in a list is small and gray, so the names below it are what a person reads first.
- A field has a name, and at most an example in it. It never has an explanation.
- A link appears without `https://`, and a long one loses its middle. The name of the site always stays whole.

## Color

- The window is gray. Color belongs to people, and to the one accent color of the desktop.
- The accent marks what needs the user, such as a mention, the start of new messages, a link, or the main button of a
  form.
- Only messages for the user have a number in the list of chats, in a pill with the accent. Another unread channel has a
  bold name and no number.
- A person has the same color in the conversation and in the list of members, where only a person who is away is gray. The
  nick of the user has the accent.
- Text has two grays: `--text`, and `--quiet` for times, topics and events. No text is transparent, because its
  contrast would change with its background.
- Text has a contrast of at least 4.5:1 on its own background, which can be the tint of a mention. With the high
  contrast of the desktop, it has 7:1.
- The colors that a sender chose appear in the message. Each of them moves toward black or white until it has this
  contrast. A link keeps the color of links.
- Color never carries a fact alone. An unread chat is also bold, and an error says what is wrong.

## Areas

- One line of 1 pixel divides two areas. There are no shadows or gradients around content.
- A gray shape is a place to write, or a selected row. Its corners are as round as
  those of a field in `libadwaita`, and the corners of a mention are smaller.
- A control is there only when it works. Each problem comes with the action that solves it.
- No row has a colored line at its side. A mention has a tint over its whole width.
- A click anywhere on a row selects or opens it, also in the empty space at its end.
- Nothing moves when a field or a row appears. A window with a form grows with it.
- A line about a problem appears above the messages, and the messages that the user reads stay where they are.
- The button of a form stays at the bottom, and only the rows above it scroll.
- One dialog at most is open. A form or a question that belongs to an open dialog is a page of it, with a button that
  leads back. Any other dialog closes the one before it. A report waits until no dialog is open, because it comes only
  once.
- An open dialog closes before the window goes to another page, such as from the chats to the first form.
- An export goes to the folder for downloads, as in a browser, so no window for files opens. A short notice names the
  folder.
- A mistake in the settings file has the line above the chat, or the small window while there are no networks. Its button
  shows where the mistake is, and all of that goes away when the file is right again.
- What a user can do with a network is in its menu. A right click, the menu key or a long press on its name opens it, and
  the page of the network has a button for the same menu.
- A chat in the list has a menu in the same way. It leaves out what makes no sense now, such as "Mark as Read" in a chat
  without unread messages.
- Icons come from GNOME, in one style. A button with an icon has a name for screen readers and a tooltip.

## States

A message of the user is gray until the server has it. One that did not arrive stays gray, and the line below it has the
reason and two buttons, "Send Again" and "Discard". Messages with the same reason share this line. From three waiting
messages on, the right end of the message field has their number and a button that stops them.

A text of more than three messages asks before it is sent. The text stays in the field until the user agrees.

Each area has a design for each of its states.

| Area | Empty | Loading | Offline or wrong |
|:--|:--|:--|:--|
| Window | The form for a network | Gray shapes after 200 ms. At the first start, "Starting…" after one second | The reason and one button, in a small window |
| List of chats | Not possible | Gray shapes, then networks at once and chats when they are known | The names are gray, and the network has an icon |
| Messages | "No messages yet" in the middle | Gray shapes after 200 ms | The messages stay, and one line above them has the reason and one button |
| Members | The area is hidden until the user opens it, and its button is there only with people | Gray shapes at the start, later the last list | The area and its button are hidden |
| Search, "Mentions" and "Saved" | What is missing, and the filters in the search | Gray shapes after 200 ms. Earlier results stay until then | The reason in the middle |
| All channels | A button that joins a channel with this name | Gray shapes, later the earlier list | One line below the list has the reason |
| Form | The button is off until the form is complete | The button is off, and the form stays readable | A wrong row is red, with the reason under its group. A refused form has the reason above its button |

Everything that loads has the same gray shapes. They stand where the content comes, with the same columns, rows and
heights, so the content moves nothing. Each drawing is the same, and nothing in it moves. Content that comes within
200 ms has no shapes before it, because they would only flash. A test compares their columns with those of real messages.

After three crashes in a row, the window opens without a chat, because the last one can be the reason. A page in its place
says that, and the user selects a chat. The search and the message field are not there until then.

## Folding

- The heading of a network and the heading of a role hide what is below them. Both have the same arrow at their right end,
  which points down, or to the right when the part is folded.
- A folded network shows the number of messages for the user inside it, and its name is no longer gray when anything in it
  is new. The number beside a role never changes.
- The open chat and each chat with a message for the user stay in the list.
- The window looks the same after a restart, and it opens with the last chat.

## The list

- Pinned chats stand above all networks, with the network in gray.
- A muted chat is gray and has a crossed bell. Only a message that it still reports makes it bold.
- The row for detached channels is gray and has the arrow of a network.
- A dragged chat is a name beside the pointer. A line in the accent color, 2 pixels high, shows where it lands. The list has no frame during the drag.

## Reading

- A chat opens at its first new message, with the message above it. If all new messages fit into the window, it opens at the end.
- A click on a notification opens the chat at its message, with the message above it. The window loads older messages for
  that if it has to.
- The word "New" stands above the first message that came while the user did not read the end of the chat. It stays there
  until the user leaves the chat.
- A message counts as read once it was visible in full in the active window. A narrow window can show the list of chats alone, and then nothing counts as read.
- A user at the end of a chat stays there in each frame, when a message comes and when the window changes.
- The place stays while the user reads. A button above the field has the number of new messages below, and goes to the first of them. It has the accent color if one of them is for the user.
- `End` goes to the newest message while the field is empty.

## Messages

- A right click, the menu key or a long press opens the menu of a message. No buttons appear below the pointer.
- The menu has what the message allows, and below the nick what the user can do with the person.
- A message is gray while its menu or a question about it is open, so it is clear which one it is.
- A pointer that goes from one message to another one selects both, with all between them. Inside one message it selects
  letters.
- "Mark as Unread from Here" moves the word "New". The open chat counts as read again only after the user has moved in it.
- Rows about people who came and left are not part of a selection.
- The keyboard goes through the messages while the focus stays in the field, so the next letter is part of a new message.
  The line above the field has the keys.

## Search

- The search takes the place of the messages. The sidebar and the header stay, so the way back is always visible.
- In all chats, the hits stand below the name of their chat, and the chat with the newest hit comes first. In one chat,
  there are no names.
- The found text has a background in the accent color. It keeps its own color and weight.
- An empty field shows the filters with an example each. A search without a hit offers the next wider one.
- A mistake in the field gets a title and one sentence that says how to write it.
- A hit opens its chat with the message near the top, below the one before it. The message has a background in the accent
  color for two seconds, because the eye has to find it once.
- An old part of a chat does not follow new messages. The button above the field says "Newest" there, or the number of
  new messages.

## Pages

- "Mentions" and "Saved" stand at the top of the list. A page takes the place of the open chat, which stays open behind it.
  Nothing in that chat counts as read then.
- "Saved" is in the list only while something is saved, or while its page is open.
- A page has the rows of the search: the name of the chat, and below it its messages with the date.
- A mention has the message above it and the one below it, in the gray of quiet text. A mention that the user has read is
  gray too, and stands below all unread ones.
- The number beside "Mentions" counts the unread ones. "Saved" has no number, because nothing there is new.
- A note stands below its message, with the sign for saved messages in front of it.
- A notice after "Save" offers a note, so nobody has to write one. A notice after "Remove from Saved" brings the message
  back with its note.
- The search on a page starts with the messages of this page.

## Peeking

- A card shows a chat for a moment, and the chat stays unread. Only "Mark as Read" and an own message change that.
- The card stands beside the list, 12 px from the edges of the open chat, and is up to 440 px wide. In a narrow window,
  it covers everything and has a button to go back.
- It has the colors and the frame of a window, and no shadow. The shade of GNOME makes the chat below it darker.
- It has the same messages, field and draft as the open chat, with the nick above the text, as on a phone.
- "Mark as Read" is there only while something is unread.
- Nothing in the chat below the card counts as read until the card closes.
- The keyboard goes into the field of the card, and at the end back to where it was.
- The list does not show that the user looked at a chat.

## People

- A click on a nick opens the card of this person. It is a dialog of the library, with the nick in its color, the state
  and the account in the middle, and then rows.
- The card appears with what the computer knows. The rest follows from the server, and nothing above it moves.
- The address, the server and the program are behind "Details". Only a click on it asks the program for its name,
  because the other person can notice that.
- A note is saved when the user leaves it, so it has no button.
- A star in the list of members stands at the right end, in gray.
- The card of the user has nothing to write or to star.
- Someone new waits on the page "Requests", which has a row above the networks only while there is a request. Such a chat
  has a bar with the decision above the message field, and no menu.
- The messages of an ignored person are nowhere: not in a chat, the search, a count or a notification. The switch on the
  card, "Undo" and the settings bring them back.

## Writing

- The line above the field always has its space, so nothing moves when a text appears in it. It has small gray text, and
  shows a hint such as the keys for a selected message.
- The line above the field names up to three people who write, and says "several people are typing…" for more of them, or
  if the names are too long for a phone. The keys for a selected message take its place for as long as they help.
- Others hear that the user writes only if the user turned that on. They never hear of a command.
- The list that completes a word is a menu of the library. It stands 6 pixels above the field, with its names above the
  word, and the field keeps the keyboard.
- It opens by itself after two letters, for at most five people who wrote in the last four hours. `Tab` opens it for
  everyone in the channel. After "#", it has the channels of the network.
- `Tab` takes the marked row, the arrows mark another one, and `Escape` closes the list until the next word. `Enter`
  always sends.
- After "/", the list has the commands with a short explanation, from the first letter on. Commands for moderation are
  there only for a user with a role. A likely mistake such as `/jion` gets the right command.
- A wrong command is never sent, and its text stays in the field. A command that only the server knows goes there, and
  the answer appears in the chat of the question.
- A nick at the start of a message gets a colon, as in other IRC programs. Everything else gets only a space.
- A person who is away is gray, as in the list of members.
- After ":" and two letters, the list has the five emoji that fit best, with their names from GTK. `Ctrl+.` opens the list
  of GTK with all emoji. A smiley such as `:-)` opens nothing.
- A long text becomes several messages, cut between words and never in a link. Near the end of the first one, a gray
  "1 message" appears at the right end of the line above the field, and then "2 messages".
- `Ctrl+B`, `Ctrl+I` and `Ctrl+E` make the selected text bold, italic or monospace, and the field shows it. Without a
  selection, they are for the next letters. Signs such as `*this*` stay as the user typed them.
- A link that does not fit into one message stays in the field, and a dialog says why.

## Drafts

- Each chat has its own text in the field. It stays when the user opens another chat, and after a restart.
- A pencil in the list marks a chat with a draft. The open chat has none, because its field shows the text.
- A folded network has the pencil of its hidden chats.

## Settings

- The settings are GNOME's own window for them. It has the same size with each page.
- A page shows the few settings that people change most. The others are behind "Advanced", and the search finds them there.
- A name says what the setting does when it is on. A second line stands below it only if the name leaves a question open.
- A setting counts at once, so there is no button to save. A removed keyword can come back with "Undo".
- With fewer nick colors, each pair of colors stays different without the red or the green cones of the eye. A test
  measures it.

## All channels

- The list is a dialog with the search on top. The keyboard is in the search, and the arrow keys move through the channels.
- The name, the number of members and the topic of a channel stand in two lines. A long topic ends after its second line.
- The line below the title says how many channels there are, and how old the list is.
- An earlier list stays visible until the next one is complete, so nothing moves below the pointer.
- When a server refuses, a line below the list says why in the words of the server. The earlier list stays in its place.
- A search without a result offers to join a channel with that name.

## Hints

- A button with only an icon has a tooltip, with the shortcut if there is one.
- A field whose content is not obvious has an example in its name, such as "Channel, such as #fedora".
- A name that is cut off shows all of its letters in a tooltip.
- An empty place says what is missing, and offers the next step if there is one.
- The first form explains the words of IRC. Later screens use them without an explanation.
- No hint repeats a text that is already visible, and no hint covers the content until the user points at something.
- A link opens at once. If its address looks like that of another site, a question names the true site first.

## Motion

Areas move for 120 ms, and lists appear over 80 ms. New messages, text and the selection never move. The setting of the
desktop turns all motion off.

## Before a screen is finished

1. Look at it at 1000, 700 and 360 pixels, in light, in dark and with high contrast.
2. Look at each state in the table.
3. Use it with the keyboard alone.
4. Remove each part that carries no fact and no action.
5. Compare it with the other screens. The same thing looks the same everywhere.
