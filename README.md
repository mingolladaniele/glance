<p align="center"><img src="docs/icon.png" width="96" alt="Glance icon"></p>

# Glance

To see my day I kept Todoist, Google Calendar and Gmail open in three Chrome tabs: a lot of RAM and a lot of attention for a quick look.

Glance shows today's events, tasks and mails to reply to in one small panel next to the Windows 11 tray icon. No browser. Measured on the installed release exe with real accounts: 0.6 to 2.2 MB private working set at rest, 6 to 7 MB with the panel open.

<p align="center"><img src="docs/demo.gif" width="450" alt="Glance: open the panel from the tray icon, complete a task, add one, edit an event start time"></p>

## Use

- Hover or click the tray icon to open the panel. Arrow keys change day, T goes back to today.
- Click a task circle to complete it, type in "Add task" to add one. Type the priority in the task name (`call the plumber p1`) and it goes to Todoist as P1, the token stays out of the title.
- Click an event to open the form next to the panel: title, day, start, duration (`45` or `1h30`), all day, calendar, place, notes. Save creates or changes it in Google Calendar, Delete asks once and the confirmation is in the form. Click away to leave without saving; Open in Google Calendar sits at the bottom of the form.
- Hover a mail from the panel or double click it to read it: subject, sender, date, the text and its links. Back (or Esc) returns to the list, Open in Gmail opens the thread, Enter on a selected row opens it too. Hover a mail to reply or archive it: archive removes the mail from the Gmail inbox, and if Gmail refuses the mail stays in the list with the reason. Click a task row to open that task in Todoist.
- Right click the tray icon for Connect Google, the config file, Start at login and Quit.

## Week view

Click Week in the header to switch from the day list to the full week.

<p align="center"><img src="docs/screenshots/week-actions.png" width="840" alt="Week view after moving an event, with Moved to Wed 11:00 and Undo in the header"></p>

- Drag an event to move it, or drag its top or bottom edge to resize it.
- Double click an event to edit it, or an empty slot to create a new one.
- Right click an event for Edit, Duplicate and Delete. Tab and the arrow keys move the selection, Enter edits it, Delete removes it and the Apps key or Shift+F10 opens the menu.
- Recurring events ask This event or All events before a move or delete. One status line and one undo history cover every change.
- Events you do not organize and calendars you cannot write are read-only; Duplicate still lands on your own calendar.
- Changes save to Google Calendar, and Undo reverts them there too. The first write of a session saves the visible week in `%APPDATA%\Glance\backups\<timestamp>.json`; every write appends before and after to `%APPDATA%\Glance\write-log.jsonl`. On a Google error the block is rolled back and the header shows a short "Not saved: ..." line.

## Install

1. Download `glance-setup-<version>.exe` from [Releases](../../releases) and run it. No admin rights: it installs for your Windows user only.
2. The installer is not signed, so SmartScreen may warn: click "More info", then "Run anyway".
3. Glance starts in the tray. Search "Glance" in Start to open it again later.

Uninstall from Settings > Apps > Installed apps. Your settings and tokens stay in `%APPDATA%\Glance` until you delete that folder.

## Setup keys

With no keys Glance shows sample data. The keys are your own: a Todoist API token, and a Google OAuth client from your own Google Cloud project, where only the accounts you add as test users (or anyone, if you publish the app) can sign in. Nothing goes to the author. Steps: [Keys in detail](#keys-in-detail).

## Build

Rust stable with the MSVC toolchain.

```
cargo build --release
cargo test
```

`pwsh -File scripts\build-installer.ps1` builds `target\installer\glance-setup-<version>.exe` with [Inno Setup 6](https://jrsoftware.org/inno-setup). `pwsh -File scripts\install.ps1` also installs it silently. `cargo run --example make_icon` regenerates `resources\glance.ico` from the tray glyph.

## Keys in detail

1. In [Google Cloud Console](https://console.cloud.google.com/) create a project and enable "Google Calendar API" and "Gmail API".
2. In Google Auth Platform, click Get started: audience "External", your email as support and contact email. In Audience add your Gmail address under Test users.
3. In Clients, create a "Desktop app" client and copy the client ID and secret.
4. In Todoist, Settings > Integrations > Developer, copy the API token.
5. Right click the tray icon, "Open config file", paste `todoist_token`, `google_client_id` and `google_client_secret`, save.
6. Right click the tray icon, "Connect Google", allow Calendar and Gmail (click Continue on the "Google hasn't verified this app" page). If you connected Google before 1.1.0, connect again from the tray menu: writing events needs the wider calendar scope, and archiving mail needs the Gmail modify scope.

In Testing mode Google expires the sign-in after 7 days and the panel asks you to reconnect. Publishing the app in Audience avoids that.

Privacy: the calendar list is read-only, calendar events are read and written so the form can create and edit them, Gmail is read and its labels can be changed so a mail can be archived. OAuth with PKCE on a loopback port, refresh token and data cache encrypted with DPAPI in `%APPDATA%\Glance`. Glance never sends mail.

License: MIT
