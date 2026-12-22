# How the effects for other headsets work

A Razer headset brings THX's effects, which only work with it. Other outputs and microphones have none.
So synapse-rs has its own: the library `synapse_rs_effects.dll`, built from the folder `effects`.

## What Windows does with it

Windows calls such a thing an *audio processing object*. The program `audiodg.exe` loads it, and hands it
the sound about a hundred times a second, on its way to the output or from the microphone. Every program
gets the result, whatever it plays or records with.

| | Output | Microphone |
| --- | --- | --- |
| Class | `{65849B46-A1EF-4D47-8019-9BD7B6ED632E}` | `{CC67C656-7A84-4F4A-8FA9-0D9302C85876}` |
| Place | For all streams together (*mode effect*). Streams that want no effects, such as your own voice, have none | For the device (*endpoint effect*) |

The effects of a device are in the registry, in
`HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render` or `Capture`, in the key
`FxProperties` of the device:

| Value | What it is |
| --- | --- |
| `{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5` to `,7` | One effect for each stream, for all together, and for the device |
| The same with `,13` to `,15` | Lists of effects. If there is one, the single ones do not count |
| `{d3993a3f-99c2-4402-b5ec-a92a0367664b},5` to `,7` | The kinds of streams that they are for |
| `{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5` | 1 if somebody switched off all effects in the settings of Windows |

## What the button installs

`synapse-rs.exe --install-effects DEVICE...` does this, with the rights of an administrator:

1. It copies the library to `C:\Program Files\synapse-rs`. Only administrators may write there, which
   matters, because a service loads it.
2. It registers both classes, in `HKLM\SOFTWARE\Classes\CLSID` and in
   `HKLM\SOFTWARE\Classes\AudioEngine\AudioProcessingObjects`.
3. It adds the class to the list of each device. Effects that are there already stay, and come first.
   What was there before is kept in `HKLM\SOFTWARE\synapse-rs\Effects`.
4. It restarts the service *Windows Audio* with everything that depends on it.

`--remove-effects` undoes all of it. What another program changed in the lists in the meantime stays.

The library has no signature. Windows can be set to load only signed ones into `audiodg.exe`. Then these
effects do nothing.

## What they are told

The running program writes `C:\ProgramData\synapse-rs\<number of the device>.toml` for each device, with
the same names as in the settings. The library follows that file while there is sound. So nothing has to
restart when a slider moves, and no other program is needed when the settings stay. Without a file, or
with a mistake in it, the sound goes through exactly as it came.

## What they do to the sound

| | How | Delay |
| --- | --- | --- |
| Equalizer | Ten filters. Neighbours change each other, so their strengths are worked out together until each range comes out as it was set | none |
| Bass boost | Up to 10 dB more below 110 Hz | none |
| Voice clarity | Up to 9 dB more around 2.8 kHz, and up to 10 dB less below 150 Hz | none |
| Normalization | Brings everything closer to -20 dB, by up to 16 dB. Noise below -75 dB stays | none |
| Voice gate | Opens within a few milliseconds and stays open for a quarter of a second | none |
| Noise reduction | Splits the sound into tones, finds out which are always there, and turns those down by up to 30 dB | 11 ms |
| Limiter | Always there while something else is on. It turns loud sounds down before they would be cut off | 1.3 ms |

Changes fade in within about 20 ms. All effects of a microphone together take 0.6 % of one processor core.

A mistake in the library would silence the PC until the service starts again. So nothing in it may panic,
and what works with the sound neither waits nor asks Windows for memory. `effects/tests/windows.rs` uses
it as Windows does.
