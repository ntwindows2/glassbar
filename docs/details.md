# How it works

What each part does, what it leans on, and what is in which file. For what the bar looks like and how to use it, see the
[README](../README.md).

Starting the bar while it runs already puts the new one in place of the old one. It does not matter where it is started from: it
cuts the tie to the terminal and goes on when that is closed.

A small guard process outlives the bar. When the bar ends, however that happens, the guard brings the Windows taskbar back.
When the bar has crashed, the guard starts it again at once, but not after three crashes within ten minutes; quitting it, or
ending it in Task Manager, is respected. Why it crashed is written to `log.txt`.

Used instead of the Windows taskbar, the bar is there again after a restart. Windows starts it twice, and whoever comes second
leaves: the entry under Startup apps is what people look for and can switch off, but Windows takes 5 to 12 seconds until it gets
to it; a task for signing in starts at once. When Windows shuts down, its own taskbar is not given back but stays on "hide
automatically", so that it begins out of sight the next time. While the bar gets ready, a helper keeps it that way for the first
seconds, and brings it back if the bar should not come. How that went stands in `signin.txt` beside the settings.

The first island opens the launcher: type to find programs and settings, a command such as `cmd`, a sum such as `12*4`, or
search the web. It knows the Start menu, the Control Panel, the desktop with its folders, and what is installed, and forgives a slip of the finger.
Used instead of the Windows taskbar, the bar also opens the launcher with the Windows key, answers Alt+Tab with live
pictures of the windows (arrows and the mouse choose, Delete closes a window, Esc gives up), and shows the icons that
programs keep in the notification area in the quick panel. The Windows key with a digit opens the program at that place, or
goes through its windows, and with Shift it opens one more. Beside the taskbar it leaves all of that to Windows.

A question can go to Claude: it is filled into a new chat of its app, or of its page if there is no app, and sending it is left to
whoever asks. `ask_name` and `ask_url` in the settings name another one; `{}` stands for the question.

Glass and accent take their colours from the wallpaper and follow it when it changes.

The meters show processor, memory, graphics card, and how fast it comes down and goes up through the network cards. A click on
one opens the list of the programs that use the most of it, with all processes of a program taken together, and virtual
machines among them; a click on a program there goes to its window. Which program uses the network is not in it: Windows
tells that only to administrators.

While a program uses the microphone or the camera, a sign for it stands beside the clock, amber for the microphone and green for
the camera, and the pill says once which program it is. This is read from what Windows keeps for its own privacy settings.

The pill announces what changes: headphones and speakers that connect or leave (with the battery, if the device has just told
it), another output that the sound moves to, the internet when it is lost and when it is back, Caps Lock and Num Lock, and a
new song with its artist. If the bar is hidden, only the pill comes up for it, in the middle, and leaves again. It says nothing
over full screen, during the first seconds after the start and after sleep, about breaks of less than three seconds, or about a
song that the window in front shows anyway. A click on such a message opens the page that belongs to it. Each kind has its
switch in the bar settings. The lock keys are looked at a few times a second; what is typed is not listened to.

Used instead of the taskbar, the bar takes the volume keys itself and shows the level on the pill, so that the pop-up of Windows has
no reason to open. When something else changes the volume and Windows opens it all the same, for example for the buttons of
headphones, it is known by its kind, its size and the moment, and is put away. With Ctrl the same keys change the brightness of
screens that can be controlled from the PC (DDC/CI). The brightness keys of laptops go to Windows, not to the bar.

Programs are opened by Explorer, which the bar asks for it. So they belong to nobody else, just as when they are opened from the
Windows taskbar, and they know what has been installed since the bar was started.

Beside the meters stands the use of AI plans: the limits that Codex writes down, and the tokens of Claude Code, which keeps no percentage
where other programs can read it. All of it comes from files on this computer.

Beside it stands a mark for every AI agent that has something to say: one that turns while it works, an amber one when it
needs you, a green one when it has finished and you have not looked yet. The pill says so too, and a click on it, or on the
agent in the panel, goes to that session. For Claude Code this comes from the small files in `~/.claude/sessions`, which are
not a documented interface and may change; for Codex from its session logs, which do not say when it waits for an answer.

Drag an icon along the bar to change its place; the order is kept, also for programs that are not pinned. A click on the
pill opens the player, the weather and a calendar.

A window that is minimised pours down into its icon, and a click on the icon brings it up out of it again (`prototype/minimise.html`
shows it). The picture for it is taken when the pointer comes near the button that minimises, and bent on the graphics card.
Only at that moment are the movements that Windows makes itself switched off for this window. Minimised in another way, with a
key for instance, it goes as Windows does it, and so do windows of programs that run as administrator, and those on another screen.

While a song plays, the pill takes the colours of its cover, and its bars and its glow follow what is sent to the speakers
(never the microphone, and nothing is kept). It listens only while the pill can be seen, and hears every sound of the computer.

The pill also shows the weather where this computer is, which Windows is asked for, or in a town chosen in its panel. It comes
from Open-Meteo, which is free for non-commercial use and needs no account. Sent there is the position, rounded to about ten
kilometres, or the town that was typed.
`"fahrenheit": true` in the settings file changes the degrees.

The pill shows what plays in any player that tells Windows about it, such as YouTube Music in a browser, with its cover;
`music_name` and `music_url` in the settings say which player is offered while nothing plays. The quick panel
switches Wi-Fi, Bluetooth, night light and dark mode; the arrows lead to networks, devices, sound outputs and brightness.
Its last three buttons lead to more switches (flight mode, keep awake, microphone), the notifications that Windows keeps, and
the settings of the bar. The night light can come on by itself, from sunset to sunrise or at set hours; what is switched by hand holds until the next of
these times. It is the bar's own, since Windows does not let programs switch its one.

The bar can hide: when a window reaches it (as it comes), never, or always. When it never hides, "Keep windows above the bar"
decides whether maximised windows end above it or go on behind it. Touch the lower edge of the screen to bring it back; over a full-screen video or
window, rest the pointer there for a moment.

The folder icon and Win+E open a file manager of its own. It is a second process of the same program (`glassbar --files`, with a
folder behind it if you like), so the bar goes on if it should ever fall over. Windows itself does the copying, moving and deleting,
with its questions before something is replaced. The third view adds up everything below a folder, with up to six threads. It keeps only the
folders and the 500 largest files in mind. Files that are only in the cloud count as nothing, links are not followed, and folders that need an
administrator are counted as missing. Keys: Ctrl+1, 2 and 3 for the views, Ctrl+T and Ctrl+W for tabs, Ctrl+L for the address, Ctrl+F to search,
Alt with the arrows to go back, forth and up, Ctrl+H for hidden files, Ctrl+Z to undo.

Right-click the bar for its menu: pin and unpin, switch between beside and instead, start with
Windows, hiding, settings, quit.

## The code

| File | What it holds |
|---|---|
| `src/main.rs` | start, the two windows, the message loop |
| `src/bar.rs` | islands, layout, panels, previews, input |
| `src/gfx.rs` | glass, text and movement on the Windows compositor |
| `src/wins.rs` | open windows, icons, pins |
| `src/taskbar.rs`, `src/fall.rs` | hiding the Windows taskbar, the guard that brings it back, and the bar after a crash |
| `src/sys.rs` | load, battery, network, volume, media |
| `src/start.rs`, `src/find.rs`, `src/apps.rs` | the launcher, what fits the words typed, the installed programs |
| `src/tray.rs` | icons of the notification area |
| `src/switch.rs` | the Alt+Tab switcher |
| `src/hide.rs` | when the bar hides |
| `src/keys.rs` | the Windows key, Alt+Tab, Win with a number and the volume keys |
| `src/level.rs` | how loud and how bright it is, on the pill |
| `src/quick.rs`, `src/gear.rs` | the pages of the quick panel, and what they control |
| `src/order.rs`, `src/cal.rs` | dragging icons into another order, the calendar in the pill |
| `src/tell.rs` | the messages on the pill, and what is worth one |
| `src/busy.rs`, `src/sense.rs`, `src/dusk.rs` | which programs use the PC, microphone and camera in use, the night light by schedule |
| `src/wall.rs`, `src/gpu.rs`, `src/ai.rs` | colours of the wallpaper, the graphics card, use of AI plans |
| `src/agents.rs`, `src/bell.rs` | what AI agents are doing, notifications |
| `src/flow.rs`, `src/bend.rs` | windows that pour into their icon |
| `src/beat.rs`, `src/weather.rs` | listening for the pill, the weather |
| `src/radio.rs` | switching Wi-Fi and Bluetooth |
| `src/files/` | the file manager: `view.rs` what it does, `draw.rs` how it looks, `hand.rs` copying, deleting and undoing, `sizes.rs` what takes the space, `disk.rs` folders and what must stay, `pics.rs` thumbnails |
| `src/open.rs` | opening programs, pages and files, by asking Explorer |
| `src/boot.rs` | starting with Windows: the entry under Startup apps, and the task that is there at once when somebody signs in |
| `src/config.rs` | the settings file |
| `src/stage.rs` | only for the pictures and videos: a stage with a wallpaper, a pointer and made-up data |

`cargo build --release` builds the bar, `cargo test` runs the tests. The compiler writes paths into the program, and with them the
name of whoever builds it. For a version that others will download, leave that out:

```powershell
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"; cargo build --release
```

`cargo build --features stage` builds the version that the
pictures in the README were made with. It shows nothing real, and starts and closes nothing; `GLASSBAR_STAGE` names the file that
describes its stage.

These environment variables are for tests. With `GLASSBAR_TEST` the bar runs beside another one that is already there.
`GLASSBAR_DATA` moves the settings folder, `GLASSBAR_TEST_WORLD` names a file with made-up headphones, networks and lock keys,
`GLASSBAR_TEST_AGENTS` a folder to look for agents in instead of the home folder, `GLASSBAR_TEST_CLASS` a stand-in window to hide
instead of the real taskbar, and `GLASSBAR_TEST_TRAY` shows only the tray icons of the process with that number.
`GLASSBAR_TEST_KNOB` gives it a volume and a brightness of its own, and `GLASSBAR_TEST_LATE` a stand-in that is not finished yet.
For the file manager, `GLASSBAR_TEST_HOME` is a made-up home folder; a test copy of it uses a clipboard of its own, opens nothing and never empties
the Recycle Bin.
A test copy also has its own corner in the registry and a task that never starts by itself, so it cannot change what starts with Windows.

## Where parts of it come from

The first idea came from [smooth](https://github.com/fursonek/smooth) by fursonek, a bar for Windows 11 under the GPL-3.0. Its
source was read before this one was begun, and some passages here follow it closely: how the icons of the notification area are
received (`src/tray.rs`), how the sound output is switched and the networks are listed (`src/gear.rs`), how a web page is fetched
(`src/weather.rs`), how the colours behind the glass are strengthened (`src/gfx.rs`), and small helpers in `src/wins.rs`,
`src/sys.rs` and `src/sense.rs`. That is why Glassbar is under the GPL-3.0 as well.
