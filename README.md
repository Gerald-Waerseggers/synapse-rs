# synapse-rs

Sets up and drives Razer devices without Synapse: what the buttons of a mouse do, macros, the
sensitivity, and the surround sound, equalizer and microphone of a headset. A settings window has all
of that. The program that looks after the devices has no window, only an icon next to the clock.

![The settings window](docs/settings.png)

It knows these two devices so far, and [others can be added](#adding-a-device):

* Razer Basilisk X HyperSpeed
* Razer Kraken Tournament Edition, with THX Spatial Audio (7.1)

Besides, any other output and microphone can be used [as a headset](#other-headsets), such as one at a
USB adapter with a CX31993 and a MAX97220. They get surround sound, an equalizer, effects and your own
voice too.

How Synapse drives them, and how that was found out, is in [docs/SYNAPSE.md](docs/SYNAPSE.md).

| | This program | Synapse 4.0.896 |
| --- | --- | --- |
| Memory | 3 MB of its own, 14 MB with what it shares with others | Not measured. `GameManagerService3`, which belongs to it, takes 97 MB of its own and 168 MB with the rest, also while Synapse is closed |
| Processor, while nothing happens | nothing | Not measured |
| On the disk | 10 MB | 1.6 GB, with its settings and logs |

## Use

Build it with Rust. If you have rustup, `rust-toolchain.toml` gets the rest:

```powershell
cargo build --release
```

This builds two programs in `target\release`: `synapse-rs.exe`, which looks after the devices, and
`synapse-rs-settings.exe`, the settings window. `synapse_rs_effects.dll` has the effects for other
headsets.

Quit Synapse with its icon next to the clock first: otherwise both keep changing the same devices.
Then:

```powershell
pwsh -File scripts\autostart.ps1
```

This copies them to `%LOCALAPPDATA%\Programs\synapse-rs` and starts the first one, now and
each time you sign in. It adds **Synapse-rs Settings** to the Start menu, and Synapse does not start
by itself any more. None of this needs administrator rights. Run it again after rebuilding.
`-Uninstall` undoes it all, except for your settings. The mouse keeps what is stored in it until
Synapse starts and sets it again.

To try the program without installing it, start `target\release\synapse-rs.exe`. It runs in the
background until you quit it with its icon, or with `synapse-rs.exe --stop`.

**Do not uninstall Synapse if you want the surround sound.** THX's driver came with it. The program
only needs that driver, and nothing of Synapse itself. The mouse needs neither.

The first time, the program takes over your profiles from Synapse. Macros come over without their
steps, so record those again. `synapse-rs.log`, next to the program, says what it did and what went
wrong.

## Settings

A click on the icon next to the clock opens the settings window. A right click has a menu to change
the profile and to switch the surround sound.

What you change counts on the devices at once, unless you untick *Try changes on the devices*.
**Apply** (Ctrl+S) saves it. If you close the window without that, the devices go back to what was
saved.

Each device has its own **profiles**. *Linked programs* are for games and the like: while one of them
is in front, its profile is used, and after that the chosen one again.

### Mouse

Click on a button in the picture to choose what it does. Each button has a second function, for while
a button with **Hypershift** is held.

| Does | What there is | Who does it |
| --- | --- | --- |
| Mouse button or wheel | Also double click, scrolling sideways, and clicking again and again | Mouse |
| Keyboard key | Any key with Ctrl, Shift, Alt and Win, also again and again | Mouse |
| Media key | Volume, tracks, brightness, browser and so on | Mouse |
| Windows shortcut | 28 of them, such as Copy, Switch apps and Screenshot | Mouse. PC for the two lists of apps and for the zoom |
| Sensitivity | Next, previous or a certain step, another one while the button is held, or with the wheel | Mouse. PC for the wheel |
| Macro | Once, several times, while held, until the next press, or one key with each press | PC |
| Profile | The next, the previous or a certain one | PC |
| Open something | A program, file, folder or website | PC |
| Type a text | | PC |
| Headset and microphone | Mute, louder, surround sound, own voice | PC |

What the mouse does is stored in it. It works without this program, and on another PC. For the rest
synapse-rs has to run. When you press a button of that kind, it lights up in the picture. That way
you can see that the PC hears it.

*Sensitivity* has up to five steps, how often the mouse reports to the PC, and how high you can lift
it until the pointer stops. *Power* has the battery and when the mouse goes to sleep.

**Macros** has recording with or without the pauses. You can also add keys, clicks, pauses, texts and
places of the pointer one by one, and change each step.

### Headset

| Here | What it does | Synapse |
| --- | --- | --- |
| THX Spatial Audio | Sounds as if speakers were around you, for 7.1 and for stereo | THX Spatial Audio |
| Mode | One of 264, most of them for a game. Programs can have their own | The same |
| Bass boost, Normalization, Voice clarity | Effects for what you hear | Enhancement |
| Equalizer | Ten ranges of tones, with presets for games, films and music | EQ |
| Volume in Windows | Of both outputs of the headset. Changes at once | Volume |
| Hear yourself | Your own voice in the headset, without delay | Sidetone |
| Voice gate | Silent while nothing is louder than this | Mic sensitivity |
| Noise reduction, Voice clarity, Normalization, equalizer | Effects for your voice | The same |
| Hear it with all effects | Plays the microphone in the headset as others hear it, while the window is open | Preview |

The headset has two outputs, *Game* and *Chat*, and a wheel on its box mixes them. The surround sound
and the equalizer are for *Game*. That has to be the output that Windows uses.

### Other headsets

On the page *Setup*, choose an output and a microphone and press *Add*. They need not belong to the same
device, and one of them is enough. The headset gets a page and profiles of its own. At first nothing
sounds different. If you plug the device in somewhere else, the program finds it again.

| Here | What it does | Who does it |
| --- | --- | --- |
| Windows Sonic | Surround sound for games and films with 5.1 or 7.1. Stereo stays as it is | Windows |
| Hear yourself | Your own voice, about 20 ms later. The microphone is in use all the time then, and the PC does not go to sleep by itself | `synapse-rs.exe` |
| Equalizer, Bass boost, Normalization, Voice clarity | The same as for a Razer headset | The effects |
| Voice gate, Noise reduction, Voice clarity, Normalization, equalizer | The same. The noise reduction takes away steady noise, such as that of a fan, but hardly a keyboard | The effects |

**The effects have to be installed once**, with the button *Install the effects* on that page. Windows
asks an administrator, and all sound stops for a moment. It puts `synapse_rs_effects.dll` into
`C:\Program Files\synapse-rs` and has Windows use it for this output and this microphone.
*Remove the effects from Windows* on the page *Setup* undoes that. After you plug the device in somewhere
else, or after its driver was installed again, press the button once more.
[docs/EFFECTS.md](docs/EFFECTS.md) tells how that works.

### The file

The settings are in `%APPDATA%\synapse-rs\settings.toml`. The program follows that file, so you can
also change it by hand: numbers that are too high or too low are brought into range, and a file with a
mistake is ignored, with a line in the log. `--settings FILE` makes either program use another file.

## Adding a device

The models are in `src/devices.rs`. A mouse that takes the same messages only needs an entry in
`MICE`, and a headset with THX Spatial Audio one in `HEADSETS`. Everything else, the settings window
too, goes by these lists.

A small helper finds most of what an entry needs. The first line shows Razer's devices on this PC with
their numbers and parts. The second asks a mouse, here number `0083`, what it has. Neither changes
anything:

```powershell
cargo run --example describe
cargo run --example describe 0083
```

| What it asks for | Where to find it |
| --- | --- |
| `product`, `synapse`, `messages`, `transaction`, `sensor`, `wireless` | The helper shows them under these names |
| `media_keys`, `events` | The parts that the helper lists for a mouse. [docs/SYNAPSE.md](docs/SYNAPSE.md#the-mouse) says what each is for |
| `code` of a button | The helper lists all buttons. If one is not known, press it and see what it does now |
| `synapse` of a button | The `inputID` in Synapse's own settings, for taking them over. It may stay empty |
| `lowest_dpi`, `highest_dpi`, `stages`, `polling` | What Synapse offers for it, or Razer's website |
| `game`, `chat` | The helper lists the parts of a headset with the names that Windows has for them |
| `sidetone` | Synapse's log for the device, in `%LOCALAPPDATA%\Razer\RazerAppEngine\User Data\Logs`: change the sidetone in Synapse, and look for *Set Sidetone* there |

If the helper gets no answer, or a mouse has no buttons there, it takes other messages. Then
`src/razer.rs` needs these too.

The picture in `src/bin/synapse-rs-settings/picture.rs` is that of a Basilisk. Buttons that it does not
know only get a label there, until you add their places.

A device of another kind, such as a keyboard, needs a list of its own and a thread that looks after
it. `src/main.rs` starts these threads, and `src/headset.rs` is a short example.

## Changing it

| What | Where |
| --- | --- |
| What a button can do | `src/action.rs`, and `src/host.rs` for what the PC does |
| What is sent to the mouse, and when | `src/mouse.rs` and `src/razer.rs` |
| The Razer headset | `src/headset.rs`, `src/dac.rs`, `src/hear.rs` and `src/thx` |
| Other headsets | `src/combo.rs`, `src/sonic.rs`, `src/hear.rs` and `src/effects.rs` |
| What the effects do to the sound | `effects` |
| What is taken over from Synapse | `src/synapse.rs` |
| The settings window | `src/bin/synapse-rs-settings` |

`cargo test --workspace` checks the messages, the settings, the macros, the import and the effects, with
stand-ins for the mouse, for THX's service and for the part of Windows that uses the effects. It never
touches the real devices. If the program runs from
`target\release`, stop it before you build again: Windows does not let a running program be replaced.

**Take care with new messages.** Razer's mice also know messages that write another serial number,
reset the mouse or change which receiver it belongs to. They are left out of `src/razer.rs` on
purpose. THX's service has an interface, `CVSSrvTHXSettings`, that makes it hang until the PC starts
again, or an administrator ends the process `VSSrv` and starts that service. The program does not use
it either.
