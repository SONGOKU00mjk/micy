# BITMOUSE protocol (as verified on a 373b:1216 receiver)

This is the protocol spoken by newer ATK/VXE hardware, including the ATK A9
Plus NK. It is **not** the older 16-byte EEPROM protocol on usage page
`0xff02`, and not the `0x4D`-checksum variant used by earlier `atk-tool`
releases.

Sources, in order of trust:

1. Captures from the real receiver.
2. ATK HUB 3.2.27 vendor bundle (command ids, payload layouts, key classes).
3. OpenMouse `src/bitmouse` and `HaloBattery` provider notes.

## Interface

The configuration collection is identified from the HID report descriptor:

- usage page `0xff05`, usage `0x0001`;
- output and input report id `0x08`;
- 63-byte vendor frame after the report id.

Do not select by USB id alone: `373b:1216` is a shared receiver, and its
keyboard/mouse collections live beside this one.

## Frame

Request (64 bytes including the report id):

```
[0] 0x08            report id
[1] checksum        low byte of sum(bytes 2..=63)
[2] 0x72            marker
[3] param length    vendor "paramLen"
[4] 0x00            sequence
[5] target          0 = device/dongle, 1 = mouse behind the receiver
[6] command id
[7] reply length    expected payload bytes
[8..]               payload, zero padded
```

Reply:

```
[0] 0x08
[1] 0x72
[2] status          0xff = error
[3] sequence
[4] target
[5] command id
[6] payload length
[7..] payload
```

Bytes past the declared payload length are stale and must be discarded. A
reply is matched on its command id; anything else is a late answer to an
earlier request.

## Commands

`(paramLen, replyLen)` must match, or the firmware rejects the request.

| id | command | paramLen | replyLen |
|---:|---|---:|---:|
| 1 | SetReportRate | 3 | 1 |
| 2 | SetDpi | 12 | 10 |
| 3 | SetSilentHeight | 4 | 2 |
| 5 | SetButtonKey | 8 | 5 |
| 7 | GetBatteryLevel | 2 | 1 |
| 8 | GetCurrentWorkerMode | 2 | 1 |
| 9 | GetCurrentMouseConfig | 19 | 17 |
| 10 | SetCurrentMouseConfig | 3 | 1 |
| 11 | SetLinearCorrection | 3 | 1 |
| 12 | SetRippleControl | 3 | 1 |
| 13 | SetMotionSync | 3 | 1 |
| 15 | GetBatteryChargingStatus | 2 | 1 |
| 21 | SetSensorSleepTime | 5 | 2 |
| 22 | SetStabilizationTime | 3 | 1 |
| 23 | GetAddressData | 10 | 13 |
| 26 | GetDeviceType | 2 | 1 |
| 28 | GetDeviceVersion | 5 | 3 |
| 31 | SetSensorModel | 3 | 1 |
| 74 | MouseCidMid | 8 | 6 |
| 129 | GetDongleConnectStatus | 3 | 1 |
| 136 | GetDongleVersion | 5 | 3 |
| 137 | GetMouseCidMidDangle | 8 | 6 |

## Configuration block (command 9)

17 bytes:

```
0  profile
1  config version
2  polling code        0=1000 1=500 2=250 3=125 4=8000 5=4000 6=2000
3  (reserved)
4  silent height
5  offset calibration  lift-off level - 1
6  motion sync        0/1
7  linear correction  0/1  (angle snapping)
8  ripple control     0/1
9  sleep seconds      u16 LE
11 debounce ms
```

Lift-off: level 1 = 0.7 mm, level 11 = 1.7 mm, `mm = (level + 6) / 10`.

## DPI table (commands 23)

Read ten-byte chunks from addresses 1, 11, 21, …, 61 and concatenate. The
result is a two-byte header followed by eight eight-byte stages:

```
0  current stage index
1  stage count (8)

stage:
0..2  x DPI      u16 LE
2..4  y DPI      u16 LE
4     blue
5     green
6     red
7     reserved
```

`SetDpi` takes one stage: `index, x_lo, x_hi, y_lo, y_hi, b, g, r, 0, apply_now`.
Writing with `apply_now = 1` selects the stage at the same time.

On this model the active stages are determined by the leading run of non-zero
entries; stage values are stored as configured, with zero meaning unused.

## Button table (command 23)

Read ten bytes at addresses 82, 92 and 102. Each chunk holds two five-byte
records, giving six buttons in order:

| index | button | record address |
|---:|---|---:|
| 0 | left | 82 |
| 1 | right | 87 |
| 2 | middle | 92 |
| 3 | back | 97 |
| 4 | forward | 102 |
| 5 | bottom | 107 |

Read record:

```
0  key class
1  modifiers
2  mouse button value
3  keycode low
4  keycode high
```

Key classes (`Lo`):

| class | meaning |
|---:|---|
| 0 | none / firmware default |
| 1 | mouse button |
| 2 | system key |
| 3 | keyboard |
| 4 | macro |
| 5 | fire key |
| 10–12 | DPI cycle / up / down |
| 13–16 | scroll up / down / left / right |
| 17–20 | profile 1–4 |
| 21 | profile cycle |
| 255 | disabled |

Mouse values: left 0, right 1, middle 2, back 3, forward 4, bottom 5.
Modifiers: Ctrl 1, Shift 2, Alt 4, Win 8, and the right-hand variants 16/32/64/128.
Keyboard codes are plain USB HID usages (`KC_A` = 4, Enter = 40, F1 = 58, …).

### Writing a button (command 5)

**The write layout is not the read layout.** The payload is five bytes, and the
modifier/mouse slots swap:

```
byte 0  keyIndex
byte 1  key class
byte 2  0 for mouse, modifiers for keyboard/system
byte 3  mouse value for mouse, keycode low otherwise
byte 4  0 for mouse, keycode high otherwise
```

Examples:

```
Right click on button 1:   05 01 00 01 00
Ctrl+A on button 3:        03 03 01 04 00
DPI cycle on button 5:     0a 00 00 00 00   (index = 5, class = 10)
```

The vendor stores an all-zero table until a record is written; an all-zero
record means “use the firmware default”, which is why reading a fresh mouse
returns six zero records while the buttons still behave normally.

## Identity

`MouseCidMid` (74) and `GetMouseCidMidDangle` (137) return:

```
0  operate
1  cid
2..6 mid  u32 LE
```

The pair is looked up in ATK HUB’s device table. For the A9 Plus NK family the
model is chosen from this pair, not from the shared USB id. CID/MID `2,26` is
the PAW3950DM variant with a 1K link and no per-stage RGB.

`GetDeviceType` (26) reports the link: 0/1/4/5 are 1K/4K/2K/8K receivers,
2/3/6/7 are wired 1K/8K/2K/4K, 8 is NearLink. The maximum polling rate is the
lower of the model’s and the link’s.

NearLink models are flagged in the vendor device table (`isNearlink`), and on
this hardware the NearLink dongle answers `GetDeviceType` with `2` (the
“wired 1K” code). The app therefore labels a flagged model as `NearLink 1K`
instead of `Wired 1K`; the polling cap is unaffected.

## Sleep behaviour

After the idle timeout the mouse stops answering. The receiver keeps answering
the dongle commands. Battery reads can be served from a receiver cache, so it
is not a reliable wake probe; `GetCurrentMouseConfig` is. The app probes with a
short timeout, shows an asleep state, and retries until the mouse wakes.
