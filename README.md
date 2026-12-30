<div align="center">

# Glassbar

**A taskbar of glass islands for Windows 11, and a file manager to go with it.**<br>
Music, weather, Wi-Fi, notifications, search: everything happens inside the bar.

<img src="docs/media/hero.jpg" width="100%" alt="The bar at the bottom of a desktop: five glass islands over a lake at dusk">

[**Download**](../../releases/latest) &nbsp;·&nbsp; [What it can do](#what-it-can-do) &nbsp;·&nbsp; [How to use it](#how-to-use-it) &nbsp;·&nbsp; [Questions](#questions) &nbsp;·&nbsp; [Build it yourself](#build-it-yourself)

One file, less than 3 MB &nbsp;·&nbsp; nothing to install &nbsp;·&nbsp; no administrator rights &nbsp;·&nbsp; written in Rust

</div>

https://github.com/user-attachments/assets/486871d0-cbf7-472e-8179-2a5e82a97526

## See it move

Icons grow under the pointer. Open windows show themselves, live. The pill dances to what is playing.

<img src="docs/media/bar.gif" width="100%" alt="The pointer runs along the icons, they grow, and a live picture of a window appears">

### Windows pour into their icon

Minimise a window, and it pours down into its icon. A click brings it up out of it again.

<p align="center"><img src="docs/media/flow.gif" width="100%" alt="A window pours into its icon on the bar and comes up out of it again"></p>

### The pill

Click it for the player, the weather and a calendar. It takes its colours from the cover of the song.

<p align="center"><img src="docs/media/pill.gif" width="580" alt="The pill opens into a player, the weather and a calendar; the next song turns it from orange to teal"></p>

It also says what changes: headphones, the internet, Caps Lock, the next song. When the bar is hidden, only the pill comes up for that, and leaves again.

<p align="center"><img src="docs/media/messages.gif" width="480" alt="Messages on the pill: Blue Buds 2 connected, no internet, Caps Lock on, a new song"></p>

### The launcher

Type to find programs and settings, to do a sum, to search the web or to ask Claude. It forgives a slip of the finger.

<p align="center"><img src="docs/media/launcher.gif" width="620" alt="Typing cal finds the Calculator, 12*4.5+8 gives 62, and a question can go to Claude"></p>

### Everything inside

Wi-Fi, Bluetooth, sound, display, notifications and settings open in the bar, not in a Windows window.

<p align="center"><img src="docs/media/panel.gif" width="420" alt="The quick panel with its pages for Wi-Fi and for the settings of the bar"></p>

### Your folders, in the same glass

The folder icon opens a file manager with tabs, thumbnails and search. The space bar shows a picture large, and what was deleted by mistake comes back with one click.

<img src="docs/media/files.jpg" width="100%" alt="A window of glass with folders and thumbnails of pictures, over a lake at dusk">

### What takes the space?

It adds up a whole drive in seconds and shows the largest first. Delete it right there. What Windows needs is marked and stays, and what is too large for the Recycle Bin is never deleted for good without asking you.

<img src="docs/media/files-size.jpg" width="100%" alt="Folders sorted by size with coloured bars; Downloads is open and shows its largest files">

| On the PC that it was made on | This one | Windows Explorer |
|---|---|---|
| Open a folder with 30 files | 0.15 s | 0.76 s |
| Open a folder with 10,000 files | 0.18 s | 0.75 s |
| Add up a folder with 54,000 files | 0.1 s | 2.5 s |
| Memory for one window | 45 MB | 160 MB |

<sub>The middle one of five tries, of three for adding up, with everything read once before. Explorer adds up in its Properties window. Yours will differ.</sub>

### Alt+Tab

Live pictures of all windows, as they are right now.

<img src="docs/media/alt-tab.jpg" width="100%" alt="The Alt+Tab switcher with live pictures of three windows">

### What goes on in your PC

<table>
<tr>
<td width="50%"><img src="docs/media/what-uses-the-pc.jpg" alt="A list of the programs that use the most memory"><br><b>What is using this PC</b><br>Processor, memory, graphics and network, program by program.</td>
<td width="50%"><img src="docs/media/ai-agents.jpg" alt="Three AI agents, one of them waiting, and how much of the plan is used"><br><b>AI agents</b><br>Claude Code and Codex tell you when they are done or need you.</td>
</tr>
<tr>
<td><img src="docs/media/notifications.jpg" alt="Three notifications in the panel"><br><b>Notifications</b><br>Read them and clear them without leaving the bar.</td>
<td><img src="docs/media/night-light.jpg" alt="Brightness and night light"><br><b>Night light</b><br>From sunset to sunrise, or at hours that you set.</td>
</tr>
</table>

### Your wallpaper, your colours

The bar takes its colours from the wallpaper, and follows when you change it.

<img src="docs/media/colours.jpg" width="100%" alt="The same bar over four wallpapers: orange, mint, pink and blue">

<sub>All pictures and videos are recordings of the bar itself. The names, songs, windows and messages in them are made up.</sub>

## How to use it

1. **[Download](../../releases/latest)** `glassbar.exe` and put it where it can stay.
2. **Open it.** The bar appears above the Windows taskbar. Nothing of Windows is changed.
3. Do you like it? **Right-click the bar** and choose **Use instead of the Windows taskbar**. It is there again after a restart.

To go back, choose the same line again, or **Quit** in the same menu. The Windows taskbar returns at once.

> [!NOTE]
> The file is not signed, so Windows may warn you when you open it for the first time. If you would rather not trust a file from the internet, [build it yourself](#build-it-yourself).

| Do this | And this happens |
|---|---|
| Click the first island, or press the Windows key¹ | The launcher opens |
| Rest on an icon | A live picture of its windows, also of those that are minimised |
| Click the pin on such a picture | That window stays in front of all others |
| Middle-click an icon | One more window of that program |
| Drag an icon | It gets another place |
| Click the pill | Player, weather and calendar |
| Scroll on the pill or the clock | Louder and quieter |
| Press a volume key¹ | The pill shows how loud it is, instead of the Windows pop-up |
| Hold Ctrl and press a volume key¹ | The screen gets brighter or darker |
| Click a meter | What is using the PC |
| Click the clock | Wi-Fi, sound, notifications, settings |
| Press Alt+Tab¹ | Live pictures of all windows |
| Press Win+1 to Win+9¹ | The program at that place on the bar, with Shift one more of it |
| Touch the lower edge of the screen | The bar comes up when it is hidden |
| Click the folder icon, or press Win+E¹ | The file manager of glass opens |
| Right-click the bar | Its menu, with pinning, hiding and quitting |

<sub>¹ When it is used instead of the Windows taskbar.</sub>

## What it can do

<details open>
<summary><b>The bar</b></summary>

- Five islands of real glass that blur what is behind them
- Icons that grow under the pointer, with a dot for what is open
- Time and date, always in sight
- Hides when a window reaches it, always, or never; comes up over full-screen video too, if you like
- There again after a restart, as soon as you sign in, and after a crash
- Calm motion for those who want less movement
</details>

<details>
<summary><b>The pill</b></summary>

- Song, cover and buttons of any player that tells Windows what it plays, also in a browser
- Bars and a glow that follow the sound, in the colours of the cover
- Weather where you are, or in a town that you choose
- Calendar
- Messages when headphones connect (with their battery), the internet goes or returns, Caps Lock changes, or a song begins
- How loud and how bright it is when you change it with the keys, also over a full-screen video
</details>

<details>
<summary><b>The meters</b></summary>

- Processor, memory, graphics card, download and upload
- A list of what uses them the most, with virtual machines among it
- AI agents: a ring that turns while they work, amber when they need you, green when they are done
- Limits of Codex and tokens of Claude Code
</details>

<details>
<summary><b>The quick panel</b></summary>

- Wi-Fi with its networks: join, leave, forget, and read the password while you type it
- Bluetooth with its devices, sound outputs, volume, brightness
- Night light by hand, from sunset to sunrise, or at set hours; dark mode
- Notifications: read, open, remove, clear all
- Flight mode, keep awake, mute the microphone, live captions, screenshot
- A sign beside the clock while a program uses the microphone or the camera
- The icons that programs keep in the notification area¹
- A switch for nearly everything the bar does
</details>

<details>
<summary><b>The file manager</b></summary>

- A window of glass with tabs, thumbnails, a list, and search in all folders
- Shows **what takes the space**: folders by size, the largest first, or the biggest files of a whole drive in one list
- Whatever is deleted goes to the Recycle Bin, and one click brings it back. What is too large for the bin stays until you say clearly that it may go for good; copying, moving and renaming can be undone too
- What Windows needs is marked, and cannot be deleted, moved or renamed there
- The space bar shows a picture or a text large; F2 renames; drag and drop works with other programs
- A ring around the folder icon shows how far copying is, and the pill says when it is done
- Would you rather keep Windows Explorer? Switch off "Folders open in glass" in the settings
</details>

## Questions

**Does it change Windows?**<br>
Only while it runs. Used instead of the Windows taskbar, it hides that one and gives it back when it ends. A small guard beside it does so even if the bar crashes. If you ever need it: `glassbar --restore` brings the Windows taskbar back, whatever happened. So that it is there after a restart, **Start with Windows** adds two things for your user: an entry under Startup apps, and a task that is quicker than that list. Both go when you switch it off. In between, from shutting down until the bar is back, the Windows taskbar stays on "hide automatically", so that it does not flash up first.

**What goes online?**<br>
By itself only the weather. For that the bar sends your position, rounded to about ten kilometres, or the name of the town that you typed, to [Open-Meteo](https://open-meteo.com). Switch the weather off and it sends nothing at all. There is no account and nobody counts anything. A web search opens in your browser and a question in the Claude app, but only when you choose it.

**Does it listen to me?**<br>
No. The pill follows the sound that is being *played*, never the microphone, and keeps nothing of it. Used instead of the taskbar, the bar has to see keys go by to notice the Windows key, Alt+Tab and the volume keys. It keeps none of them.

**Which Windows does it need?**<br>
Windows 11 on a PC with an Intel or AMD processor. This is an early version that has run on one PC so far. If something looks wrong on yours, please [tell me](../../issues).

**What about more than one screen?**<br>
The bar stands on the main screen.

**How do I remove it?**<br>
Go back to the Windows taskbar, switch off **Start with Windows** if it is still on, choose **Quit**, and delete `glassbar.exe` and the folder `%LOCALAPPDATA%\glassbar`. Should the Windows taskbar hide itself afterwards, that is a switch of Windows: Settings, Personalization, Taskbar, Taskbar behaviors.

<details>
<summary><b>More things it does not do</b></summary>

- Which program uses the network is not in the list: Windows tells that only to administrators.
- Claude does not share the percentage of its plan with other programs, so the bar shows tokens.
- Windows of programs that run as administrator are minimised the way Windows does it.
- The files in which AI agents write what they are doing are not official and may change.
- The battery of headphones is shown only when they report it to Windows.
</details>

## Commands

| Command | What it does |
|---|---|
| `glassbar` | starts it the way you used it last; the first time beside the Windows taskbar, where it changes nothing |
| `glassbar --replace` | makes it your taskbar, also after a restart |
| `glassbar --restore` | brings the Windows taskbar back for good, whatever happened |
| `glassbar --quit` | ends the running bar |

The settings are in `%LOCALAPPDATA%\glassbar\config.json`, and problems are written to `log.txt` beside it.

## Build it yourself

You need [Rust](https://rustup.rs) and the C++ tools of Visual Studio.

```powershell
cargo build --release
.\target\release\glassbar.exe
```

`cargo test` runs the tests. [How it works](docs/details.md) explains the parts, and what is in which file.

## Thanks

- [Open-Meteo](https://open-meteo.com) for the weather (CC BY 4.0)
- [windows-rs](https://github.com/microsoft/windows-rs), which makes all of Windows reachable from Rust
- [smooth](https://github.com/fursonek/smooth) by fursonek, which gave the first idea and showed how some of the Windows plumbing works. [Which parts](docs/details.md#where-parts-of-it-come-from) follow it is written down.

## Licence

[GPL-3.0](LICENSE), the same as smooth. You may use, change and share Glassbar; if you share a changed version, share its source as well.
