# How Synapse drives the mouse and the headset

This describes Razer Synapse 4 (`RazerAppEngine` 4.0.896) with two devices, as found on 22 December 2026: a Basilisk X
HyperSpeed with firmware 1.1, and a Kraken Tournament Edition whose box in the cable has firmware 0.90. Its surround
sound comes from THX's driver 3.2.3.0. [The last section](#how-this-was-found-out) says how, and what could not be
checked.

Synapse is an Electron program. It loads web pages for each device, and these make the messages:

```
pages for the mouse    -->  messages of 90 bytes  -->  mouse
                       -->  Razer's driver        -->  keys, macros and programs on the PC
pages for the headset  -->  a message of 37 bytes -->  box in the cable: your own voice
                       -->  THX's service         -->  surround sound, equalizer, microphone
```

* [The mouse](#the-mouse)
* [The headset](#the-headset)
* [THX Spatial Audio](#thx-spatial-audio)
* [Where Synapse keeps its settings](#where-synapse-keeps-its-settings)
* [What this program does differently](#what-this-program-does-differently)
* [What is missing here](#what-is-missing-here)
* [How this was found out](#how-this-was-found-out)

Numbers in messages are hexadecimal, unless they are in a column "size" or say otherwise.

## The mouse

The USB device `1532:0083` is the mouse's receiver. To Windows it is seven input devices:

| Part | What it is |
| --- | --- |
| `mi_00` | The mouse. It also takes the messages below, as feature reports. Windows keeps a mouse for itself, but these reports are allowed if a program opens it without asking to read or write |
| `mi_01&col01`, `mi_02` | Keyboards, for buttons that are keys. Windows keeps these for itself |
| `mi_01&col02` | Media keys: report `02`, with the numbers of the keys that are held. It takes numbers from 0 to `23C`, and any program can listen to it |
| `mi_01&col03` | Power keys |
| `mi_01&col04` | Razer's own keys: report `04` |
| `mi_01&col05` | What happens to the mouse: report `05` |

### Messages

A message has 90 bytes, and so has the answer. Windows wants a zero in front of both, which is the number of the report.

| Byte | Content |
| --- | --- |
| 0 | 0. In an answer: 0 not looked at yet, 1 busy, 2 done, 3 failed, 4 the mouse is asleep or off, 5 not known, 6 and 7 no such profile or part |
| 1 | A number that the answer has too. Synapse counts from 0 to 30, and this program always takes 31. Other mice want `3F` or `FF`, as the [driver for Linux](https://github.com/openrazer/openrazer) has it |
| 2 to 4 | 0 |
| 5 | Size of the content |
| 6, 7 | Class and number of the command. For a question, the number has `80` added |
| 8 to 87 | The content |
| 88 | All bytes from 2 to 87, combined with XOR |
| 89 | 0 |

The answer is fetched from the same place. Synapse looks for it every 30 ms with a wireless mouse and every 5 ms with
others, up to ten times, and then sends the message again, up to 20 times. Numbers of two bytes have the high one first.

| Size, class, number | Content | Meaning |
| --- | --- | --- |
| 2, `00`, `81` | | Firmware version |
| 2, `00`, `04` | Mode, 0 | 0 normal, 3 everything is up to Synapse's driver |
| 1, `00`, `05` | Milliseconds | Pause between two reports: 1, 2 or 8 for 1000, 500 or 125 per second |
| 7, `04`, `05` | Memory, X, Y, 0, 0 | Sensitivity in DPI now |
| 3 + 7n, `04`, `06` | Memory, step in use, n, and for each step: its number, X, Y, 0, 0 | The steps of the sensitivity. They count from 1. A question has the size 80 |
| 2, `07`, `80` | | Battery. The second byte is the level, from 0 to 255 |
| 1, `07`, `01` | Level | From when on the battery is low |
| 2, `07`, `03` | Seconds | Time until it sleeps |
| 10, `02`, `0C` | Memory, button, layer, function, size, five bytes | What a button does. For a question, the first three are enough |
| 80, `02`, `84` | | The numbers of all buttons |
| 3, `0B`, `03` | 0, sensor, 0 or 1 | Whether the sensor follows what it learned about a surface. This sensor is number 4 |
| 4, `0B`, `0B` | 0, sensor, kind, height | When a lifted mouse stops moving the pointer. Kind 1 has the heights 0 to 2 for low, medium and high. Kind 2 goes on lower than it stops: 0 medium and low, 1 high and low, 2 high and medium |

The mouse has **two memories**. Number 0 counts now, and is filled from number 1 when the mouse was off. Number 1 lasts.
Each has two **layers** of buttons: 0 for the usual one, and 1 for while Hypershift is held.

The buttons have these numbers: 1 left, 2 right, 3 wheel, 4 back, 5 forward, 9 wheel up, 10 wheel down and `60` for the
one behind the wheel. As a function there are also `68` and `69`, for scrolling left and right.

| Function | Meaning | Its bytes |
| --- | --- | --- |
| 0 | Nothing | |
| 1 | Button of a mouse | The button |
| 2 | Keys | One bit for each of the eight keys such as Ctrl, and the number of another key, as in USB |
| 3, 4, 5, `0F` | A macro in the mouse. This one has no space for any | |
| 6 | Sensitivity | 1 up, 2 down, 3 and a step, 5 and X and Y while it is held, 6 next, 7 previous |
| 7 | Profile. This mouse has one | |
| 9 | Power keys | |
| `0A` | Media key | Its number in two bytes |
| `0B` | Double click | 1 |
| `0C` | Hypershift while it is held | 1 |
| `0D` | Keys, again and again | As for 2, and the milliseconds in between in two bytes |
| `0E` | Button of a mouse, again and again | The button, and the milliseconds in between in two bytes |
| `11` | One of Razer's own keys | Its number, which comes as report `04` |

The mouse takes and keeps anything that has this form, also what makes no sense. So an answer that says "done" does not
prove that a function works.

Report `05` tells what happens to the mouse. Its second byte says what:

| | Content | Meaning |
| --- | --- | --- |
| `02` | X, Y | The sensitivity changed |
| `09` | 2 or 3 | The mouse went to sleep, or is there again |
| `31` | Level, 1 if it charges | Battery |

Synapse also knows messages that **write a serial number** (22, `00`, `02`) or another colour of the case (3, `00`,
`06`), **reset the mouse** (1, `00`, `0B`) and **change what it is paired with** (3, `00`, `41` and 2, `00`, `42`). They
were never tried, and this program does not have them at all, so that no mistake can send them.

### What Synapse does with a button

While it runs, Synapse sets the mode to 3. Then Razer's driver sees every button first. What the mouse can do by itself
is written into both memories. For macros, programs, texts, shortcuts of Windows and other profiles, Synapse stores
"nothing" in the mouse, and the driver tells it when the button is pressed. When Synapse quits, it sets the mode back to
0, and those buttons do nothing at all.

## The headset

The USB device `1532:0520` is the box in the headset's cable. It has two outputs, a microphone, and an input device,
`mi_05&col01`, for messages of 37 bytes. They start with report `04`, and answers with report `05`.

| Message | Meaning |
| --- | --- |
| `04 40 01 12 77`, level | How loud you hear yourself, from 0 to `0F`. 0 is off. There is no answer |
| `04 20 02 00 30` | Read two bytes at address `0030`, the version of the firmware. The answer is `05 90 00` for 0.90 |

Synapse shows 0 to 100 for your own voice, and sent `09` for 60. That fits 15 steps. The headset cannot say what is set,
and forgets it without power.

The balance between both outputs and the bass are wheels and buttons on the box, which work without the PC. Everything
else that Synapse offers for this headset is done by Windows (volume) or by THX.

## THX Spatial Audio

This is a driver of its own, which Synapse installs with the headset. It works without Synapse. Its parts:

* An effect that Windows applies to the headset's outputs, and one for the microphone.
* The service `VSSrv`, which has the settings and hands them to these effects.
* `VSHelper`, which runs for each user and tells the service which output Windows uses.
* A folder, `C:\ProgramData\THX\usb\1532\0520`, with the headset's settings and a file for each surround mode. There are
  264 modes, 248 of them for games. 21 more files are for sound without surround: 16 of the same modes, and 5 equalizers
  for games.

Windows knows these things about each output and the microphone, under
`{d5e8f0ab-4de6-4d91-ab21-68868dda6a4a}`: the kind (number 0, `VSHP` or `VSMic`), the file with its settings (number 1,
only for outputs), and what was set the last time that something was played there (number 6 as JSON, and 7 in the form
of the messages).

There are two ways to the service, and both are needed.

### Messages to the service

The service listens on a port of this PC, with [ZeroMQ](https://zeromq.org). The registry says which one it is, in
`HKLM\SOFTWARE\THX\Discovery` under `thx:sa:service`. The content is written as
[Protocol Buffers](https://protobuf.dev). A question has three parts, and the service never answers when one is missing:

```
x-address:tcp://...               the address of the service
x-originator:...                  any name for the program that asks
x-payload: THXMessage {           1: Any { 1: "type.googleapis.com/thx.sa.<Name>", 2: message }
                                  2: the same name as above }
```

| Name | Content | Meaning |
| --- | --- | --- |
| `Register` | 1: number of a process | Which user it is for. This has to come first |
| `SetPreset` | 1: number, 3: { 1: mode, 3: surround on, 4: output, 5: hardware } | Goes to a mode |
| `State` | See below | Sets everything at once |

The answer has the status as field 1 (0 is good), a text as 2 and the state as 3. The number of an order is that of the
last state plus one. If something else changed the state in the meantime, the status is `8000000C`. The most important
fields of a state:

| Field | Meaning |
| --- | --- |
| 1 | Number of the state |
| 2 | Surround on |
| 3, 4 | Hardware and output |
| 5 | Name of the mode |
| 6 | Equalizer: 31 numbers in dB |
| 9, 10 | Normalization: on, and 0 to 100 |
| 13, 17 | Bass boost: 0 to 100, and on |
| 14, 18 | Voice clarity: 0 to 100, and on |

Synapse shows ten ranges of tones, from 31 Hz to 16 kHz, with -12 to +12 dB. It makes 31 numbers of them: a zero, and
then each value three times.

The service remembers a state for each mode, with and without surround, in `HKCU\Software\THX\SpatialAudio\UserState`.
`SetPreset` brings back the one of that mode, and after a restart the service still has the last one.

### Calls to the service

The rest goes through COM. The numbers are the place of a function in its interface.

| Interface | Function | Meaning |
| --- | --- | --- |
| `CVSSrvAudioSession` | 3, 10 | Start, and which output the service looks after, with the file that has its settings |
| `CVSSrvSettings` | 3, 15, 16 | Start, and which microphone the others are about |
| | 22 | Play the microphone with all effects, but see below |
| | 23, 24 | The microphone's equalizer: ten numbers in dB |
| | 25, 26 | The microphone's effects, by number |
| `CVSSrvTHXSettings` | | The surround settings. See below |

The effects of the microphone: 2 and 3 voice gate (on, and dB), 6 and 7 noise reduction, 8 equalizer on, 10 and 11
clarity, 14 and 15 normalization. Where there are two, the first is on or off and the second goes from 0 to 100.

Number 22 is not used here. It does nothing unless some program uses the microphone, because the effect that plays it
only runs then, and it plays on the output that Windows has for calls. The settings window opens the microphone and
plays it on the headset's game output by itself. Windows leaves out THX's equalizer and surround sound for that.

**Never use `CVSSrvTHXSettings`.** While the service has no state, already asking for a value crashes in there and
leaves a lock behind. From then on nobody gets an answer from the service, and Windows cannot stop it either. An
administrator has to end the process `VSSrv` and start the service again, or the PC has to restart. That happened
during this work, and the sound went on as it was. The messages above do the same without that danger.

### Why Synapse's sound settings can do nothing

The service has a state only once somebody told it which output it looks after. `VSHelper` does that, but only when a
THX device becomes the usual output of Windows. If that was something else since the PC started, the service answers
"Cannot get state for current device" to everything that Synapse asks for, and Synapse does not show it. This was so on
the PC where this program was made. This program tells the service by itself, for the headset's game output, and
Windows keeps its usual output.

## Where Synapse keeps its settings

In `%LOCALAPPDATA%\Razer\RazerAppEngine\User Data\Default\Local Storage\leveldb`, a
[LevelDB](https://github.com/google/leveldb) database. The entries `synapse_131` for the mouse and `synapse_1312` for
the headset (their USB numbers as decimal ones) hold all profiles as JSON. Macros are in another database next to it, in
a form of the browser.

This program reads the first one when it has no settings yet, and never writes there.

## What this program does differently

* The mouse stays in its normal mode, and Razer's driver has nothing to do. The buttons that need the PC send the number
  of a media key that does not exist, from `110` on. USB leaves these numbers free, and Windows does nothing with them.
  This program listens for them, and knows also when a button is let go.
* More is in the mouse itself. "Switch apps", for example, is Alt+Tab as keys of the mouse, so it works on every PC and
  when no program runs.
* The profile that you chose is in both memories. What is only tried in the settings window, and profiles of linked
  programs, are only in the first one. The lasting memory gets changes after they were left alone for 20 seconds,
  because it wears out a little each time.
* Before anything is written, the mouse is asked what it has, and only what differs is sent.
* Left click cannot get lost: if no button had it, the left button keeps it.
* Only the headset's game output gets the sound settings. The output for voices stays as it is.

## What is missing here

* The mouse cannot be paired with another receiver, and its firmware cannot be updated.
* Surfaces cannot be measured by hand, and Razer's own mouse mats are not in a list. The height at which a lifted mouse
  stops can be set.
* The steps of Synapse's macros are not taken over, only their names.
* Accounts, settings in the cloud, lighting (neither device has any) and everything for other devices.

## How this was found out

* The programs and libraries below were read with [REA](https://github.com/morluto/rea), without running them. Most of
  what is here comes from the JavaScript of Synapse's pages for these two devices, which it keeps in its cache.
* Synapse writes a log for each device, with the messages that it sent and the answers.
* Questions were sent to both devices, and the answers compared with what Synapse had set.
* THX's messages describe themselves inside `ThxV3Native`, and the COM interfaces inside `VSSrv.exe`.
* This program then set the mouse, and `cargo run --example describe 0083` showed that it had everything.
* Very quiet tones were played on the headset's game output and recorded again behind THX's effects, while this program
  set the sound. Every range of the equalizer came out as it was set, to within 0.6 dB. At 100, bass boost gave 9 dB at
  31 Hz, normalization made the quiet tones 16 dB louder, and voice clarity gave 11 dB at 2 kHz and took away the lowest
  tones. With surround each side also reaches the other ear, in another way for each of the two modes that were tried.
* The microphone's effects were set one by one, and another connection to the service had them all.

| File | SHA-256 |
| --- | --- |
| `RazerAppEngine.exe` | `a66a5e3755f4d2520f03e1a63753796cc57f07bacd129e5bec3bec261ae2e447` |
| `app.asar` | `e7a524aca1771251ca4f851441a97cac1c33929891b291ed34deb7adfc1831ec` |
| `mapping_engine.dll` | `c64e539437b50da2b1f2e4155d8cbb0fb1c3e1ebaad894caf509bad97e9857f9` |
| `simple_service.dll` | `f8e3886c1d83e37accebd40d4b72d5f26c1d3b5d09a6b72707a27f089c196f2b` |
| `ThxV3Native_v1.1.42.1.dll` | `5de7cbbcdb0ddb70e5622d6570fb2debb5186ae1182e693d4f212e5df1ec835a` |
| `VSSrv.exe` | `6350256319b534b9555379a21e5bcc7ddcc77c60e0ff182bff1db19a40cbd7c8` |

What could not be checked:

* A press of a button that has one of the numbers from `110` on. The mouse keeps these functions, and any program can
  listen to the reports. The settings window shows whether a button arrives.
* What the microphone's effects sound like, because the microphone was muted.
* Your own voice at other levels than 60, for which Synapse was seen to send `09`.
* How Synapse turns its sensitivity of the microphone, from 0 to 100, into dB.
* Kind 0 of the height at which a lifted mouse stops. The mouse says that before anybody sets it, and this program
  leaves it like that until you choose a height.
* That number 0 of the two memories is filled from number 1 when the mouse was off.
