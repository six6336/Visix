# Controls, Mouse & Keyboard, DualSense & Trainer Guide

---

## 1. Mouse & Keyboard (`LARP_CONTROLS=auto|mnk|pad`)

Stock `larp` only supported keyboard-as-gamepad buttons with no mouse input. Our **Enhanced Fork (v2+)** adds Raw Input (`WM_INPUT`) mouse camera look, mouse triggers, scroll-wheel cycling, PC keyboard key-cap prompts, and customizable `controls.ini` keybinds.

### Capturing & Releasing the Mouse
- In `auto`, an active physical controller takes priority. Keyboard/mouse mapping returns after the last active pad has been idle for 300 ms, or immediately when it disconnects. `mnk` keeps the configured bindings available regardless of past controller input.
- While captured, a sampled short button/trigger press remains available to the next current pad reading for up to 100 ms. This does not change key bindings, extend mouse movement or generate repeated presses.
- **Capture mouse:** Wait for startup shader compilation to finish, then **left-click inside the game window** (when no controller is active, or anytime when `LARP_CONTROLS=mnk`).
- **Release mouse:** Press **`F10`** (opens the settings overlay) or **`Alt+Tab`** out of the window.

### Default PC Keyboard & Mouse Bindings
The default profile is **Darner**: the keys of Darner's native build, as Visix Hustler has them.

| Keys | Pad | On foot | In a vehicle | Pilot's seat |
|---|---|---|---|---|
| `Shift` | `LS` | run | lean forward | nose down |
| `Space` | `A` | jump, climb | handbrake | |
| `Ctrl` | `B` | crouch, back | lean back; back while the phone is up | nose up |
| `Backspace` | `B` | back | back | back |
| `R` | `X` | reload, melee | `X` | |
| `F` | `Y` | enter | get out | get out |
| `E`, Right, `4` | D-pad Right | interact | the same | rudder (`E`) |
| `Q`, Mouse5 | `RB` | cover | `RB` | rudder (`Q`) |
| `Tab` | `LB` | weapon wheel | `LB` | `LB` |
| `C`, Mouse3 | `RS` | look behind | look behind | look behind |
| `Caps Lock`, Mouse4 | `LS`+`RS` | focus | | |
| `V` | View | map | map | map |
| `Esc` | Menu | pause | pause | pause |
| Up, `1` / Down, `2` / Left, `3` | D-pad | phone / info; held, the quick navigation / left | the same | the same |
| `G` | - / `LS` | quick throw, detonate | | landing gear |
| `X` | - | switch shoulder | | |
| Mouse wheel | - | next / previous weapon | | |
| `N` / `H` | `LS` / `B` | | horn / lights | |
| `W` / `S` | | move | gas / brake | throttle up / down (`RT` / `LT`) |
| `A` / `D` | | move | steer | roll |
| `Alt` held | right stick | the mouse is the right stick | the same | the same |
| Left / right mouse | `RT` / `LT` | shoot / aim | shoot (`RB`) / - | fire (`RB`) / `LT` |

Quick throw, the shoulder and the wheel's weapons are the game's own actions, which no pad button has (build 1.0.2.1).

### The Visix layout (the default before 1.0.0)
`profile = visix`: on foot, in the HUD and hand to hand the PC keys of Red Dead Redemption 2, at the wheel and in the air those of Grand Theft Auto V. The game knows only the pad's buttons, so two actions of one button share its keys, and the key caps on the screen name the on-foot keys (for `X` that is `R`: `F` gets out of a vehicle).

| Keys | Pad | On foot | In a vehicle | Pilot's seat |
|---|---|---|---|---|
| `Shift` | `LS` | run | lean forward | |
| `Space` | `A` | jump, climb | handbrake | fire (`RB`) |
| `Ctrl` | `B` | crouch, back | lean back; back while the phone is up | back while the phone is up |
| `Backspace` | `B` | back | back | back |
| `F` | `X` | melee | get out (`Y`) | get out (`Y`) |
| `R` | `X` | reload | `X` | |
| `E` | `Y` | interact, enter | `Y` | `Y` |
| `Q` | `RB` | cover | radio (D-pad Left) | `RB` |
| `Tab` | `LB` | weapon wheel | `LB` | `LB` |
| `C` | `RS` | look behind | look behind | look behind |
| `Caps Lock` | `LS`+`RS` | focus | | |
| `V`, `M` | View | map | map | map |
| `P`, `Esc` | Menu | pause | pause | pause |
| `Alt`, Down | D-pad Down | info; held, the quick navigation | the same | the same |
| `B`, Right | D-pad Right | satchel | | |
| Wheel click, Up | D-pad Up | phone | phone | phone |
| `G` | | walk slowly | horn (`LS`) | landing gear (`LS`) |
| `H`, `X` | | | lights, duck (`B`) | |
| `W` / `S` | | move | gas / brake | throttle up / down (`RT` / `LT`) |
| `A` / `D` | | move | steer | rudder (`X` / `B`) |
| `Num8` / `Num5`, `Num4` / `Num6` | | | | nose down / up, roll |
| Left / right mouse | `RT` / `LT` | shoot / aim | shoot (`RB`) / - | fire (`RB`) / `LT` |

The vehicle keys need `keyboard_driving`, which the launcher turns on for keyboard and mouse.

**Alt with another key.** Held, D-pad Down opens the game's quick navigation (camera, markers), whose choices are `Menu`, `LB`, `RB` and `X`. While its key is held in a vehicle, `Q` is `RB` and `F` is `X` again, not the radio and the way out; gas, brake, steering and leaning stay. The mouse wheel is `LB` (up) and `RB` (down) then, because `Alt+Tab` belongs to Windows. `Alt+Esc` goes to the game and not to Windows, and the hotkeys other programs registered (`Alt+Space`, `Alt+R`, ...) are off while `Alt` is held in the game's window; `LARP_ALT_KEYS=0` leaves both to Windows. A program that watches the keyboard itself still sees its keys. `Alt+Tab`, `Alt+F4` and `Alt+Enter` (full screen) work as ever, and the game does not get `Tab` and `Enter` pressed so. `Alt+Shift` and `Ctrl+Shift` do not change the keyboard layout in the game. Shift pressed five times still asks for Windows' Sticky Keys; turn that shortcut off in Windows (Settings, Accessibility, Keyboard).

**Ctrl and the phone.** `B` puts the phone away, but at the wheel it is the lights, and `Ctrl` leans. The layer does not read whether the phone is up, so it goes by the keys: after D-pad Up (wheel click, Up) or `Enter`, `Ctrl` is `B` in a vehicle, until ten seconds after `B` was first sent. It is `B` in a garage's menu too. A call that comes by itself and was not answered with `Enter` is not known: `Backspace` is always `B`.

### The Modern PC layout (the default of earlier versions)

| Action | Default Key / Mouse Button | Xbox Equivalent |
|---|---|---|
| **Move / Steer** | `W` `A` `S` `D` | Left Stick |
| **Camera Look / Aim** | **Mouse Movement** *(or `I` `J` `K` `L`)* | Right Stick |
| **Shoot / Accelerate (Gas)** | **Left Mouse Button** *(or `X`)* | Right Trigger (`RT`) |
| **Aim / Brake / Reverse** | **Right Mouse Button** *(or `Z`)* | Left Trigger (`LT`) |
| **Sprint** | `Left Shift` | `A` |
| **Confirm / Accept** | `Enter` | `A` |
| **Jump / Handbrake** | `Space` | `X` |
| **Reload / Cancel / Back** | `R` / `Backspace` | `B` |
| **Enter / Exit Vehicle** | `F` | `Y` |
| **Interact / Context** | `E` | D-Pad Right |
| **Weapon Wheel** | `Tab` / **Mouse Side Button 4** | Left Bumper (`LB`) |
| **Take Cover** | `Q` / **Mouse Side Button 5** | Right Bumper (`RB`) |
| **Cycle Weapons / D-Pad Left-Right** | **Mouse Scroll Wheel** | D-Pad Left / Right |
| **Crouch / Stealth** | `Left Ctrl` | Left Stick Click (`L3`) |
| **Look Behind** | `C` / **Middle Mouse Click** | Right Stick Click (`R3`) |
| **Focus / Special** | `CapsLock` *(default; configurable as `focus` in `controls.ini`)* | Left + Right Stick Click (`LS+RS`) |
| **Phone / D-Pad** | `1` `2` `3` `4` *(or Arrow Keys)* | D-Pad Up / Down / Left / Right |
| **Camera Mode / View** | `V` | View / Select |
| **Pause / Map** | `Esc` / `P` / `M` | Menu / Start |
| **Larp Settings Menu** | **`F10`** | — |
| **Larp Performance Overlay** | **`F9`** | — |
| **Borderless Window Toggle** | **`Alt + Enter`** | — |

### Trigger vibration of Xbox controllers
Xbox One and Series pads have a motor in each trigger. `F10` → Controls → **Xbox trigger vibration** (also in the launcher; `LARP_IMPULSE_TRIGGERS`, on) drives them: braking and ABS on the left, wheelspin, sliding, gear shifts and a damaged engine on the right, crashes and landings on both. It needs exactly one Xbox pad, by cable or the Xbox wireless adapter; over Bluetooth Windows may not offer these motors. With any other set of pads nothing changes. The vehicle part is for build `1.0.2.1`.

### Controls profiles
`F10` → Controls starts with a **Controls profile** row. **Darner (default)** is the first table above, **Visix** the second, **Modern PC** the third (the ini names follow Xbox buttons: `sprint` is A, `jump` is X, `crouch` is L3). **Classic PC** maps traditional PC action-game keys onto the title's Default pad scheme so the in-game *effects* match: `Shift` runs (L3, not A), `Space` jumps (A, not X), `Ctrl` crouches (B, not L3), `F`/`E` interact or enter (Y), `Q` takes cover (RB), `Tab` is the loadout (LB), `C` looks behind (R3), `Caps Lock` is Focus, `Mouse3`/`B` melee (X), `V`/`M` the map (View), `T` the phone, and — in a vehicle — `G` horn (L3), `Q` radio / vehicle menu (D-pad Left), `H` headlights (B), `Space` handbrake (A); in an aircraft's pilot seat the flight keys (below); `Mouse4` / `Mouse5` held for the puzzle drag (below). A `profile = classic` file written before those keys existed stays Classic PC and takes them at the next start. Picking a preset replaces every binding (sensitivity and the other options stay); changing even one binding turns the profile into **Custom**. It is saved as `profile = visix|modern|classic|custom` in `controls.ini`; a file without that line is Visix when it binds nothing, Modern or Classic PC when it holds exactly that layout, and Custom otherwise, so existing files keep working unchanged. This Classic PC mapping is for the title's **Default** control scheme (not Classic).

**Darner**, the default, has the keys of Darner's native build: Shift runs, Space jumps, R reloads, Ctrl crouches, F enters and leaves, Q or Mouse5 takes cover, C or Mouse3 looks behind, CapsLock or Mouse4 focuses, Alt gives the mouse the right stick; at the wheel N is the horn and H the lights; in the air Q / E yaw, Shift / Ctrl pitch and G the landing gear. On foot the mouse wheel changes the weapon, G throws at once and X changes the shoulder. The Visix profile stays the default and keeps its keys.

These last three work the game's own actions, which no pad button has (build `1.0.2.1`, through its script function for that): `next_weapon`, `previous_weapon`, `quick_throw` and `switch_shoulder` in `controls.ini`, unbound outside the Darner profile. `WheelUp` and `WheelDown` name the mouse wheel for the first two; on the phone, in menus, on the map, in the weapon wheel and in vehicles it stays D-pad Left / Right.

Every control takes several keys (`move_up = W, UP`). In `F10` → Controls press `Enter` on a row, then `Insert`, then the key to add beside the ones it has.

### Sharing `F10` settings (export / import)
`F10` → Picture → **Export settings** writes every `F10` setting to `larp-settings-export.ini` beside `settings.ini` and shows it in Explorer; **Import settings** (same tab; `F10` → Display → Menu in the new look) reads such a file chosen in the Windows file dialog and applies it through the menu's own save. The file has `[larp-settings]` (`format`, `version = 1`), `[settings]` (the `settings.ini` options), `[menu]` (the menu's own options and start options) and `[controls]` (profile, mouse options, keyboard driving and, for a Custom profile, every binding). Unknown keys are ignored; invalid values are skipped, and the result line says how many were applied, skipped and ignored and whether some wait for the next start. Never exported or imported: folders and paths (`pipeline_cache_dir`, anything `*_dir` / path / DLL / device-like), and the memory budgets (`stream_budget`, `card_budget`), which depend on the machine. An option fixed by an environment variable or the command line is skipped.

### Optional Vehicle Controls (off by default)
- **Keyboard driving** (`keyboard_driving = 1` in `controls.ini`, or `LARP_KEYBOARD_DRIVING=1`): in the driver's seat (not aircraft), `W` / `S` are gas / brake, `Shift` / `Ctrl` lean, and the left mouse button is `RB`.
- **No vehicle camera auto-center** (`vehicle_auto_center = 0`, or `LARP_VEHICLE_AUTO_CENTER=0`): in a vehicle the camera stays where you left it.

- **Horn / radio / headlights** (`horn = G`, `radio_wheel = Q`, `headlights = H` in `controls.ini`; unbound by default): while driving with `keyboard_driving` on, hold to sound the horn (`LS`), send D-pad Left (radio on foot, indicator / vehicle menu at the wheel), or toggle headlights (`B`). The key's on-foot action is replaced at the wheel.

- **Pilot-seat flight keys** (`flight_throttle_up/down`, `flight_yaw_left/right`, `flight_pitch_down/up`, `flight_roll_left/right`, `flight_fire`, `flight_gear`; unbound by default, the **Classic PC** profile binds the keys below): in the pilot's seat of a plane or helicopter the keys send the pad inputs of the game's aircraft scheme: throttle / climb `RT`, brake / descend `LT`, yaw left / right `X` / `B`, pitch and roll on the left stick, fire `RB`, landing gear `L3`. Classic PC profile defaults (the keys of upstream PRs #482 / #794 plus the numpad as alternates): `W` or `Num8` nose down, `S` or `Num5` nose up, `A` or `Num4` roll left, `D` or `Num6` roll right, `Q` or `Num7` yaw left, `E` or `Num9` yaw right, `Num+` / `Num-` throttle up / down (`LMB` / `RMB` are `RT` / `LT` as always), `Space` or `Num0` fire, `G` landing gear. NumLock must be on for the numpad keys. A key bound to flying does only that while flying; `LMB` / `RMB` stay `RT` / `LT`. `flight_mouse = 1` (or `LARP_FLIGHT_MOUSE=1`, off by default) flies pitch / roll with the mouse instead of turning the camera. Not yet verified in game: the aircraft pad mapping follows the scheme described in upstream PRs #482 and #794.

These need build 1.0.2.1 (checked at start) and change nothing when left off.

### Puzzle drag (swipe / drag / turn minigames)
Mouse movement normally feeds the right stick as a *speed* (it springs back to the center about 40 ms after the mouse stops) or, with `LARP_MOUSE_CAMERA=direct`, the camera only; the move keys give the left stick eight full-length directions. Minigames that want a stick *held* at an angle, pushed part-way, or turned round smoothly are hard that way.

`left_stick_drag` / `right_stick_drag` (unbound by default; the **Classic PC** profile binds `Mouse4` / `Mouse5`, the side buttons): hold the key and move the mouse; that stick follows the mouse like a thumb on the stick, stays where you leave it while the key is held, and recenters on release. Circling the mouse turns the stick round its rim. The camera pauses while a drag key is held. `stick_drag_range` (mouse counts from center to a full stick, default 400; `LARP_STICK_DRAG_RANGE`) sets how far to move. A side button bound to a drag no longer presses `LB` / `RB` (Tab / Q still do in the Classic PC profile).

### Customizing Keybinds & Sensitivity (`controls.ini`)
`controls.ini` is **optional** (defaults work automatically without creating it). To customize bindings or sensitivity:
1. Copy [`docs/controls.example.ini`](controls.example.ini) into your main **`Larp\`** folder and rename it to **`controls.ini`** (next to `options.ini`).
2. Edit any key or sensitivity value and restart the game.

### Showing PC Key-Cap Button Prompts In-Game
The caps name the mouse buttons `LMB`, `RMB`, `MMB` (the wheel click), `M4` and `M5`, and the mouse itself, which is the right stick, `Mouse` or `M` with an arrow. A D-pad direction shows the key it has besides its arrow and digit (`MMB` for the phone), an icon of several directions the arrows. The wheel's turning cannot be bound and has no cap: it presses D-pad Left / Right. The game's animated prompts keep the pad's picture.

With `LARP_PROMPTS=auto` (the default) key caps are chosen at start when `LARP_CONTROLS=mnk` is set or no controller is connected. To force them anyway (for example with a pad plugged in), set in `Larp\bin\launch.ps1`:
```powershell
$env:LARP_PROMPTS = 'keys'
```

---

## 2. PlayStation DualSense / DualSense Edge / DualShock 4

Enhanced `larp.exe` includes **native HID support** over **both USB and Bluetooth** — no third-party remappers needed!

1. **Close DS4Windows and Steam completely** before launching! Both tools intercept or create virtual Xbox controllers that conflict with native HID polling.
2. Connect your DualSense or DualShock 4 via USB or Bluetooth and launch `series-s.cmd` or `series-x.cmd`.
3. **PlayStation Prompts** (`Cross`, `Circle`, `Square`, `Triangle`, `L1`–`R2`, `Touchpad`) activate **automatically** when `LARP_PROMPTS=auto` detects a PlayStation controller.
4. **Full PS5 DualSense Features** activate **automatically** whenever a PlayStation pad is connected — including pads woken from sleep or plugged in **after** `larp` starts (build `1.0.2.1`; Xbox controllers keep stock Xbox rumble and trigger behavior while no PlayStation pad is connected, and `LARP_PROMPTS=auto` is still chosen once at start):
   Xbox controllers have their own part below.
   - **Adaptive Triggers** (`LARP_DS_TRIGGERS=1`, default auto): byte-accurate PS5 trigger effects (`Weapon`, `Feedback`, `MultiFeedback`, `Slope`, `Vibration`, `MultiVibration`) on L2 & R2 over USB and Bluetooth. Active triggers are automatically released (`0x05`) and rumble motors stopped when the game exits so triggers do not stay stiff.
   - **R2 Vehicle Throttle Notch** & **PS5 Rumble Curve**: authentic PS5 70% R2 car throttle bump and PS5 dual-motor rumble split.
   - **Dynamic Light Bar**: follows the title's live PS5 light bar effects (e.g. flashing red/blue police lights) unless overridden via `LARP_DS_LIGHTBAR`.
   - **USB Audio Haptics (`PadHaptics`)** (`LARP_DS_HAPTICS=1`, default auto): streams the title's `PadHaptics` submix to channels 3–4 (the actuators) of the 4-channel USB DualSense audio endpoint when connected over USB. Channels 1–2 are zeroed, so the **DualSense built-in speaker stays silent**.
   - **Not with `SDL3.dll`:** the trigger effects and the light bar are sent by larp's own HID reader, which only runs while pads are read through XInput. If `SDL3.dll` is in `Larp\bin\` (or in the folder `LARP_SDL_PATH` names) and starts, SDL becomes the pad source and reads the gamepads it recognizes, a DualSense included, and larp's HID reader is not started, so the triggers and light bar get nothing from the game. `play.log` tells which path is active: `host pads: from SDL <version> (<path>)` means SDL, while `PlayStation pad connected` and `PlayStation pad active: ...` mean the HID reader. To get them, remove or rename `SDL3.dll`, or point `$env:LARP_SDL_PATH` in `launch.ps1` at an empty folder. See #1083 for reading PlayStation pads over HID even with SDL present.
5. **Optional Customization** (in `Larp\bin\launch.ps1`):
   - `$env:LARP_DS_LIGHTBAR = 'FF0080'` (override dynamic light bar with a fixed hex RGB color, `'off'`, or `red`/`amber`/`magenta`/`white`)
   - `$env:LARP_HAPTICS_GAIN_DB = '8.0'` (adjust USB actuator haptics gain in dB; set `LARP_DS_HAPTICS = '0'` to disable)
   - `$env:LARP_DS_TRIGGER_RUMBLE = 'wall'` (use rigid wall instead of 28–80 Hz vibration for scalar trigger rumble fallback)
   - `$env:LARP_PROMPTS = 'xbox'` (if you prefer Xbox ABXY icons on a PlayStation pad)

---

## 3. Other Controllers via SDL3 (Switch Pro, 8BitDo, Generic Bluetooth/USB Pads)

Without extra files, `larp.exe` reads pads through **XInput**, which only sees Xbox controllers (and pads that pretend to be one). A Nintendo Switch Pro Controller, 8BitDo pads in Switch/Android mode, or a generic Bluetooth gamepad can work everywhere else in Windows and still do nothing in the game.

`larp.exe` can read those through **SDL3**'s gamepad API. It loads `SDL3.dll` at startup if the file is there; the package does not ship it.

1. Download the official Windows build from the [SDL releases](https://github.com/libsdl-org/SDL/releases): `SDL3-<version>-win32-x64.zip` (larp is built against SDL 3.4's headers; take a 3.4.x or newer release).
2. Extract **`SDL3.dll`** only, into **`Larp\bin\`** (next to `larp.exe`). To keep it somewhere else, set `$env:LARP_SDL_PATH` in `Larp\bin\launch.ps1` to that folder.
3. Start the game as usual. `Larp\logs\play.log` says which reader is in use:
   - without the DLL: `host pads: from XInput, which sees no DualShock 4 or DualSense: SDL3.dll not loaded from …`
   - with it, when a pad connects: `host pads: connected: <pad name>`
4. As with the DualSense, close Steam (Steam Input) and remappers such as DS4Windows / BetterJoy, so the pad isn't seen twice.

Notes:
- **Button prompts are chosen once at start.** If the pad is connected after the game has picked its prompts, `LARP_PROMPTS=auto` can show keyboard key caps. Force the style you want in `launch.ps1`: `$env:LARP_PROMPTS = 'xbox'`. Also make sure `LARP_CONTROLS` is not `mnk`.
- **Input starts once pipeline compilation reaches 100 %**, the same as for any pad.
- **A DualSense read by SDL gets no adaptive triggers or light bar effects** (see section 2). Leave `SDL3.dll` out if you only play with a PlayStation pad.

### Nintendo Layout: Buttons by Printed Letter Instead of Position

SDL reports face buttons **by position**: the bottom button is Xbox **A**, which on a Nintendo pad is printed **B**. So when the game shows "A", you press the button labelled B (and X/Y are swapped the same way). The shoulders, triggers, `+`/`−` and stick clicks already line up (L/R = LB/RB, ZL/ZR = LT/RT, `+` = Menu, `−` = View).

To have the printed letters match the on-screen Xbox letters instead, give SDL a mapping with A↔B and X↔Y swapped. SDL reads `SDL_GAMECONTROLLERCONFIG` from the environment when it starts, and `launch.ps1` only clears `LARP_*` variables, so add this line to `Larp\bin\launch.ps1` next to the other `$env:` lines. It covers the **Nintendo Switch Pro Controller** over Bluetooth (`0500…`) and USB (`0300…`):

```powershell
$env:SDL_GAMECONTROLLERCONFIG = "0500b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,`n0300b7e67e0500000920000000006803,Nintendo Switch Pro Controller,a:b1,b:b0,back:b4,dpdown:h0.4,dpleft:h0.8,dpright:h0.2,dpup:h0.1,guide:b5,leftshoulder:b9,leftstick:b7,lefttrigger:a4,leftx:a0,lefty:a1,rightshoulder:b10,rightstick:b8,righttrigger:a5,rightx:a2,righty:a3,start:b6,x:b3,y:b2,misc1:b11,"
```

- The mapping is SDL's own default for this pad with only `a`/`b` and `x`/`y` exchanged; `` `n `` separates the two lines.
- Other pads have their own GUID (the first field). Take that pad's default SDL mapping and swap the same four entries.
- Remove the line to go back to positional buttons. It is read only at startup.
- Updating larp replaces `launch.ps1`, so add the line again after an update.

---

## 4. Native `mods\` Loader & Trainers (WorldSmith / Z-ROX / Kerosene)

Enhanced `larp.exe` loads `.dll` and `.asi` mods natively at startup — no `xinput1_4.dll` proxy needed:

1. Create a **`mods`** folder inside your `Larp\` folder (`Larp\mods\`).
2. Drop your trainer `.dll` or `.asi` (e.g., `worldsmith.dll`) into `Larp\mods\`.
3. **Z-ROX Controller Hold (`LARP_TRAINER=1`):** When `LARP_TRAINER=1` is set, `larp.exe` maps the shared Z-ROX memory page (`0x5A52_4F58_0000`) so navigating the Z-ROX menu on a gamepad pauses D-Pad / A / B / LB / RB inputs in-game automatically.
4. Set `$env:LARP_NO_MODS = '1'` if you want to temporarily boot with all mods disabled.
5. The Visix launcher does all of this from its **Mods** button: it opens the `mods` folder beside `Visix.exe` (read by Visix and Visix Hustler), turns a mod off by adding `.off` to its file name, and starts the game without mods when the box at the top is cleared.
