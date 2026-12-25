# Typewriter Tracker — desktop widget

A cute pixel typewriter that sits on your desktop and tracks your
tasks. Tick a task off and it's saved permanently to a completed history. Drag the
red body of the typewriter to move the whole window around your screen.

![Typing a task onto the paper and ticking one off](docs/demo.gif)

- Type straight onto the paper; every key clicks, Return dings.
- Sort tasks into topics on a sticky note, drag to reorder, tick off into history.
- Optional two-way sync with a Notion table.

Built with [Tauri](https://tauri.app) (Rust + a single HTML file) for **macOS**.
Notion sync is optional: without it the widget works fully offline.

![The widget with a few tasks on the paper](docs/screenshot.png)

---

## Set it up on a Mac

You need three things installed. Paste each command into the Terminal app; skip
any you already have.

1. **Apple's command line tools**
   ```
   xcode-select --install
   ```
2. **Node.js** — download the LTS installer from https://nodejs.org and accept the
   defaults.
3. **Rust** — run this, pick the default installation, then close and reopen
   Terminal:
   ```
   curl --proto '=https' --tlsv1.2 https://sh.rustup.rs -sSf | sh
   ```

Then get the project (**Code → Download ZIP** on GitHub, and unzip it). In
Terminal, type `cd ` with a space after it, drag the project folder onto the
window and press Enter.

### Build the app

```
npm install
npm run build
```

The first build takes a few minutes. The finished app appears in:
```
src-tauri/target/release/bundle/macos/Typewriter Tracker.app
```
Drag it into **Applications** (replace the old copy when updating). It opens in
the middle of the screen and behaves like a normal window. Drag the red body to
move it, use the **–** in the top-right to minimise it, and press **⌘Q** to quit.

It's signed "ad-hoc", which is fine for an app you built yourself. It isn't
notarised by Apple, so a copy sent to another Mac is blocked the first time it's
opened. If you trust where it came from, allow it in System Settings → Privacy &
Security → **Open Anyway**.

### Start it automatically at login (optional)
System Settings → General → Login Items → **+** → pick Typewriter Tracker.

### Working on the code

```
npm run dev
```
runs the widget straight from the project folder. **Run one copy at a time.** The
installed app and `npm run dev` keep separate local copies of your list, so having
both open means two widgets syncing the same Notion table with different task
orders.

```
npm test
cd src-tauri && cargo test
```
run the tests. They use a pretend Notion, never your real table.

---

## Windows (untested)

The widget is made for macOS and the current version hasn't been tried on
Windows. `npm run build` only makes a Mac app, but `npm run dev` may work. You'd
need:

- Node.js (LTS) from https://nodejs.org
- Rust from https://rustup.rs
- "Build Tools for Visual Studio" from
  https://visualstudio.microsoft.com/visual-cpp-build-tools/, with **"Desktop
  development with C++"** ticked

Then, in PowerShell in this folder, run `npm install` and `npm run dev`. For
Notion sync, put your settings in `src-tauri/notion_config.json`.

---

## Using it

- **Add** — just start typing: the text appears on the paper itself, on the
  dashed line under your tasks, and Enter commits it. The typewriter's own keys
  work too, and Return commits the same way.
- **Edit** — click a task's text, change it, press Enter. Escape cancels.
  Clearing the text entirely deletes the task.
- **Topics** — every task has a small topic tag on the right. Click it to pick a
  topic or make a new one. The chips along the top of the paper filter the list;
  while a topic is selected, new tasks join that topic automatically. You can also
  type the topic inline: `book flights #travel`.
  A topic only gets a chip while it has at least one task still to do, so the row
  stays short. Finishing the last task on a topic just retires its chip — the
  topic itself is untouched: your completed tasks keep it, it still shows in
  history and in the Notion table, and it comes straight back the moment a new
  task uses it.
- **Managing topics** — the `⋯` chip (or right-click any topic chip) opens the
  topics panel, listing every topic — including ones with no active tasks, shown
  greyed out — with how many tasks use it:
  - `✎` renames it. The name becomes editable on the note itself — change it and
    press Enter, and the panel redraws so you can carry on. Every task carrying
    that topic follows the rename, in the widget and in Notion.
    Changing just the capitals (`work` → `Work`) works too. While it saves to
    Notion the note goes read-only and says "saving…" — a rename moves each tagged
    row in turn, so it can take a few seconds on a busy topic. Topic names can't
    contain commas, because Notion doesn't allow them.
  - `✕` deletes it. An unused topic goes on one click; one that is still in use
    asks "sure?" first, then deletes the topic and leaves those tasks untagged.
    The tasks themselves are never deleted.
- **Reorder** — every task and every topic has a `⠿` handle on its left. Hover it
  (the cursor turns to a grab hand), then drag the row up or down to its new
  place; the list parts to show where it will land, and drop commits it.
  Dragging a task while a topic filter is on only reorders within that topic —
  it won't jump a task past ones the filter is currently hiding. Dragging near
  the top or bottom edge scrolls the list along with you.
- **Tick off** — click the checkbox. Completed tasks move to **history**.
- **When you added it** — every task records the date it was typed. Hover a task
  to see it, and it's listed against each entry in **history**. It also syncs to
  Notion as an **Added** column you can sort or filter by.

Task and topic order live only on this device — they're not written to Notion,
since Notion's table has no custom row order of its own to hold them.

## Where does my data go?

Your tasks, topics and completed history are saved by the app's built-in webview
storage, so they persist between launches automatically — and, if Notion sync is
on, they are mirrored to your Notion table both ways. The **export** button copies
your whole history as Markdown checkboxes you can paste into Notion or Obsidian
any time.

## Notion sync (optional)

With sync on, your Notion table and the widget are two views of the same list:

- Adding, editing, re-topicing or ticking off in the widget updates Notion about
  a second later. If a download from Notion happens to be in progress, your edit
  is sent the moment it finishes rather than waiting for the next check.
- Doing any of the same **in Notion** flows back to the widget, within about 25
  seconds (and immediately whenever the widget window regains focus or is
  brought back into view).
- Deleting a task in the widget archives the Notion row, so it is recoverable
  from Notion's trash rather than destroyed.

Your local copy is always written first, so if Notion is unreachable nothing is
lost — the widget shows "offline — saved locally" and pushes the backlog on the
next successful sync. That includes opening the app with no internet: it keeps
trying and catches up by itself. If the same task is changed in both places at once, the
widget's pending edit wins.

### One-time setup
**Start with a new, empty table.** Every row in the table becomes a task in the
widget, and ticking, editing or deleting tasks changes those rows.

1. In Notion, make a table (database) with a **Name** column (title, the default).
   The app adds the columns it needs on first launch — **Topic** (select),
   **Done** (checkbox), **Added** (date) and **Completed** (date) — so you don't
   have to.
2. Go to https://www.notion.so/my-integrations, create an **Internal** integration,
   and copy its token.
3. Open your table, click the ••• menu -> Connections, and connect your integration
   (or add the table from the integration's own Connections tab).
4. Copy your database ID: open the table as a full page and grab the 32-character
   block in the URL, right before the `?v=`.
5. Copy `src-tauri/notion_config.example.json` to `notion_config.json` and fill
   it in, changing `enabled` to `true`. Put it in
   `~/Library/Application Support/com.lucy.typewritertracker/` (make that folder if
   it isn't there; in Finder, **Go → Go to Folder…** gets you to Application
   Support). The installed app can't see the project folder. `npm run dev` reads the
   same file, falling back to `src-tauri/notion_config.json`. Your token is never
   packed inside the app.
   ```json
   {
     "enabled": true,
     "notion_token": "your_token_here",
     "database_id": "your_database_id_here"
   }
   ```
6. Restart the app (or `npm run dev`). Your tasks appear in Notion, and anything
   already in the table appears in the widget.

Set `"enabled": false` to turn syncing off without deleting your details. The
footer then says "notion off", as it does if sync was never set up. The widget
still works fully offline; it just stops talking to Notion.

### Editing from the Notion side
- Type a new row's **Name** and it becomes an active task in the widget.
- Tick **Done** in Notion and the widget moves it to history; untick it and the
  task comes back to the paper.
- Set **Topic** in Notion and the widget picks up the new topic, chip and all.
- Editing the **Topic** column's options in Notion works too: the widget's chips
  follow. A topic you delete there disappears from the widget once nothing uses
  it, and topics you add there show up as chips even before any task uses them.

**Keep `notion_config.json` private** - it holds a token that can write to your
Notion. `.gitignore` excludes it wherever it sits, so it won't be committed; only
the placeholder `notion_config.example.json` is in the repo. If a token is ever
exposed (even briefly pushed and then deleted, since Git history keeps it),
regenerate it on your integration's page.

## Tweaking

- Window size / start position: `src-tauri/tauri.conf.json`. To have it float
  above every other window, set `"alwaysOnTop": true` there.
- The whole widget (look, sounds, behaviour): `src/index.html`
- Sounds are designed in `src/index.html` (`clickGraph` / `winGraph`), but in the
  app they're played by macOS itself (`play_sound` in `src-tauri/src/lib.rs`),
  not by the web view. The web view's own audio could go permanently silent
  after the Mac slept or the app sat idle, until the app was restarted.
- Text size: the `--pixel-lg` / `--pixel-sm` variables at the top of
  `src/index.html`.

## Fonts and credits

Tasks and topics are set in **Pixelify Sans**, bundled at
`src/pixelifysans.woff2` under the SIL Open Font License 1.1 (full licence in
`src/pixelifysans-OFL.txt`). It's included in the app rather than fetched from
Google Fonts, so the widget still works offline.

The bundled file is the variable version, so bold weights are real rather than
faked. Unlike a strict bitmap font it isn't locked to a pixel grid, so you can
set `--pixel-lg` / `--pixel-sm` to any size you like without the strokes going
uneven.

Some glyphs aren't in the font — the ✓ tick, the ✎ ✕ ⋯ icons and the ⠿ drag
handle — so those fall back to Courier automatically.

Inspired by [Tina Huang](https://www.youtube.com/@TinaHuang1) and her video
[Learn 10X Faster In 10 Minutes](https://youtu.be/sbmP6i-MChk).

The typewriter, sticky-note and app-icon artwork was generated with ChatGPT.

## License

MIT (see `LICENSE`), except the Pixelify Sans font, which is under the SIL Open
Font License 1.1.
