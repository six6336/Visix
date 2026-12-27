VISIX
=====
Made by six#0189 on Fluxer.

Setup
1. Extract the whole zip to a simple folder, for example C:\Visix. Do not put it in OneDrive,
   on the Desktop or in Program Files.
2. Open Visix.exe. The language list is at the top right.
3. Complete the three steps:
   - Game folder: choose the folder that contains game_scarlett_master.exe.
     The game is not in this package; you need your own legal copy.
   - Computer: the launcher checks it by itself. The "Crash guard" button is optional.
   - NVIDIA files: press "Download" (about 118 MB, from NVIDIA's own page).
4. Press PLAY.

Visix and Visix Hustler
  The package has two separate programs. Choose one at the top of the launcher; it remembers. PLAY starts
  the one chosen. Visix translates the console's commands. Visix Hustler (experimental) runs the game with
  a PC renderer of its own and translates none. Starting with Visix is advised.
  - Visix Hustler has to be prepared once: press "Prepare render.pack". The file is made on your computer
    from your own game; then it is compiled for your graphics card. It wants at least 12 GB free and can
    take long. "Stop" breaks it off; it goes on from there later. When it is done the button says PLAY.
  - Its settings, saves and cache are separate (the VisixHustler folder). When it is ready it asks
    whether to copy your Visix saves; after that neither touches the other's.
  - The graphics mode, controls, resolution, picture quality and frame generation in the launcher go to the
    program chosen, and so do "Detailed settings...". In the game: F1 or F10. Its counter: F3 or F9.
  - The two cannot run at the same time.
  - Resizable BAR has to be on in the BIOS. It can use more card memory than Visix: on an 8 GB card the
    memory was seen to fill up and the game to slow down. Not tested on 6 GB cards, nor on AMD or Intel.
  - render.pack is game content. Do not share it, and do not take one from anybody.

Photos
  "Photos" in the launcher shows the photos taken with the phone in the game and those saved in its photo
  studio. They can be looked at and copied out; nothing there changes or deletes them. The photo
  studio's pictures are PNG files in the screenshots folder (from Visix 1.0.4 on).

Cache on another drive
  "Cache..." in the launcher puts the prepared shaders and unpacked game data on another drive. It can
  copy what is there, so that nothing is prepared again, and asks before the old copy is deleted.
  Visix Hustler's own cache stays in its folder.

Going on with the saves of another build
  Drop the other build's data folder (or the 7952987A folder in it, or a zip of that) onto the
  launcher's window. "Load..." also looks in the usual places by itself. The other build keeps its
  saves; saves already in Visix are not deleted but moved to data\save-backups.
  The window shows the folder of your saves; "Open" opens it.

The first start takes long. Shaders are prepared on your computer, which may be slow meanwhile.
Do not close it. Later starts are shorter. Keep at least 20 GB free on the disk
(32 GB if Visix Hustler is to be prepared too).

Settings (Visix)
  "Detailed settings" in the launcher is the same as the F10 menu in the game. Leave what you do
  not know at its default; the reset button at the bottom left resets the open tab. Each value
  says whose default it is: "High (Series X default, PS5 Pro)".
  "Graphics preset" sets every graphics option as on Series S, Series X or PS5 Pro. The resolution is
  free; changing another option makes it Custom. The PS5 Pro preset was made by feroz.
  If the picture flickers or looks grainy indoors with the PS5 Pro preset, set "Soft shadows" to "high"
  (the preset sets it to "low").
  Your own settings are kept and come back with Custom.
  "Visix recommended" chooses settings for your card; nothing changes until you press Save.
  What you change with F10 is shown in the launcher when the game closes.

In the game (Visix)
  F10         Settings
              The classic menu comes first; its top row, "Menu style", switches to the new look.
  "Visix Menu" in the pause menu (Menu / Options, or Esc) opens the same settings, always in the
  new look; a pad needs no F10.
  F9          Performance display
  F7          First person
  Alt+Enter   Full screen
  Achievements have a tab in F10. They are kept on this computer (data\7952987A\achievements.txt),
  not in an Xbox account. The notice is silenced or turned off in the same place.

Trainer (Visix, optional)
  The Trainer tab in F10 (in both menu styles): player, weapons, vehicles, police, weather and time, teleport, money. No option
  turns itself on. Some of those you turn on (invincibility, for one) are on again at the next start;
  "All switches off" is below the sections.
  It can affect saves, missions and achievements. Before its first use, once a day, the saves are copied
  to data\7952987A\save-backups. The trainer of Visix Hustler is in its own F1 menu.

HDR (Visix only, not tested by its maker)
  Turn HDR on in Windows for the main display, then in the launcher: Detailed settings > Display > HDR.
  The two lines below it are for the brightness of the menus and of your screen.

Mods (optional)
  The package has no mods. The "Mods" button in the launcher opens the folder for them; .dll and .asi files
  go there and can be turned on and off one by one. Clear "Start the game with mods" to play without them.
  A mod runs on the computer with all the user's rights. Take mods only from trusted sources.
  Mods were not tested, and not every mod will work. Once a day, before a start with mods, the saves are
  copied to the save-backups folder. Do not use the Trainer in F10 together with another trainer.

PlayStation controllers (Visix)
  DualSense, DualSense Edge and DualShock 4 need no extra program and work over USB and Bluetooth.
  With Controls set to "PlayStation controller" in the launcher, the game shows PlayStation buttons. The
  DualSense's adaptive triggers, light bar and vibration are supported; detailed haptics work over USB
  only, and the pad's speaker stays silent. DS4Windows and Steam must be closed. Not tested in this package.

Keys (keyboard and mouse)
  With the mod TrueKeys in the game folder, TrueKeys handles the keyboard and the mouse and the keys
  below do not apply. To use Visix's keys instead, take TrueKeys out or add LARP_TRUEKEYS=0 to
  bin\visix.env. With TrueKeys, open F10 from the pause menu: it also sees the keys pressed in F10.
  The default layout is "Darner", the one Visix Hustler has.
  Shift run         Space jump, climb     Ctrl crouch        F enter/leave a vehicle
  E interact        R reload, melee       Q cover            Tab weapon wheel
  C look behind     Caps Lock focus       V map              Esc pause
  G throw           X switch shoulder     Mouse wheel: previous/next weapon
  Side mouse buttons: 4 focus, 5 cover    Wheel button: look behind
  Up arrow (1) phone   Down arrow (2) info, held: quick menu   Left/right arrow (3, 4)
  Alt held: the mouse is the right stick (small games such as picking a lock)
  Driving  W/S gas, brake   Space handbrake   N horn   H lights   F get out   Shift/Ctrl lean
           Ctrl puts the phone away; Backspace always goes back
  Flying   W/S throttle   A/D roll   Q/E rudder   Shift/Ctrl nose down/up   G landing gear
           Left mouse fire   F get out
  Alt+Tab, Alt+F4 and Alt+Enter work as usual. If Windows asks about Sticky Keys after five
  presses of Shift, turn that shortcut off there.
  For most actions the game knows only the pad's buttons, so two on one button share its key (R).
  F10 > Controls (in the classic menu) has other layouts (Visix, Modern PC, Classic PC) and
  changes single keys.

Frame generation
  RTX 50      2x, 3x, 4x
  RTX 40      2x; 3x and 4x need XeMFG (below). Without it 2x runs even if 3x is chosen
  RTX 20/30   2x (AMD FSR), no extra file needed
  Others      2x (AMD FSR)
  Any card    2x (Intel XeSS), below
  5x and 6x are only in Detailed settings (and F10); they were not tested in Visix.
  Turning it on when the normal frame rate is very low adds input delay.

3x and 4x on RTX 20/30 (optional, not tested)
  Press "Enable 3x/4x (download)" in the launcher. It takes MFG Unlocker 1.7.3, a file of another
  project, from its author's page: https://github.com/dashdogy/MFG-Unlocker
  It is not part of Visix. If the picture breaks or DLSS stops working, remove it with the same
  button; AMD FSR 2x is used again.

Faster DLSS on RTX 20/30 (optional, not tested with Visix)
  Press "Faster DLSS..." in the launcher; the button is there only on these cards. It takes DLSSG for
  SM86 0.4.3-bugfix2 (146 MB), a file of another project, from its author's page:
  https://github.com/sdli1995/dlssg_for_sm86
  It makes Ray Reconstruction faster, and DLSS on Performance and Ultra performance: by its author's
  measurements about 10-15% more fps. It needs NVIDIA driver 580 or newer and does not work together
  with MFG Unlocker or XeMFG. Its settings are in bin\sm86\dlssg_sm86.ini.
  It is not part of Visix. If the picture breaks or the game does not start, remove it with the same button.

Intel XeSS frame generation (optional; one player tried it on an RTX 3070)
  Choose "2x (Intel XeSS)" in the Frame generation list. The two files it needs come from Intel's own
  page (about 24 MB) and go into bin\xess. It works on any card; on NVIDIA and AMD it makes 2x at most.
  While it is chosen, DLSS and FSR frame generation, NVIDIA Reflex and XeMFG are off. Choose another
  entry of the list to turn it off. It is not part of Visix; Intel's licence applies.

XeMFG (optional; tried only at 2x on one RTX 50 card)
  Intel's model makes the extra frames and NVIDIA DLSS-G shows them, up to 6x. The button is
  there on every card, but it needs an NVIDIA RTX card to work.
  Press "Enable XeMFG (download)" in the launcher. It takes MFG Unlock 2.0.0, a file of another
  project, from its author's page, and the two files it needs from Intel's:
  https://github.com/mavismmg/MFGAdaUnlock-RenoDx
  Then choose 2x or more under Frame generation; the frame generator must be Skodar or DLSS.
  Ctrl+Home opens its panel in the game. If the Generator line on the General page does not say
  Intel XeFG, it is not working. While it is installed, the 3x/4x MFG Unlocker is not loaded.
  It is not part of Visix. If the game does not start or the picture breaks, remove it with the
  same button.

Settings to start with, by graphics card
  The easy way: press "Visix recommended" in Detailed settings; it chooses for your card. Its choices:
  Card memory      Graphics mode  Resolution      Image quality   Frame rate limit
  6 GB             Series S       1920x1080       Performance     Default (the game's own)
  8 - 10 GB        Series X       your screen's   Balanced        60
  12 GB and more   Series X       your screen's   Quality         60
  These are only a start; the result depends on the card, the processor and the resolution.
  On RTX 20 and 30 the button also chooses the lighter DLSS model, K (Detailed settings > DLSS model).
  - If the card has room to spare: raise Image quality first, then try Ray Reconstruction and
    Full-detail reflections. Both ask more of the card and its memory.
  - On a 6 GB card: keep Ray Reconstruction, Full-detail reflections and Ultra GI off. A frame rate
    limit of 30 gives steadier play. 2560x1440 is too much for these cards.
  - Frame generation: advised if you get at least 40 frames without it. It needs card memory too.
  - Cards other than RTX (GTX, AMD, Intel): the picture is upscaled with AMD FSR. Not tested.
  - RAM: 16 GB or more is advised. With 16 GB, close programs such as the browser before playing.

If it is slow, try in this order
  - Image quality: Balanced, Performance, last Ultra performance (fastest, blurriest)
  - Ray Reconstruction off (F10 menu)
  - Graphics mode: Series S
  - On a laptop, plug in the charger; on battery the graphics card is much slower

Windows warning
  The files are not signed, so Windows may warn about an unknown publisher.
  Do not turn off your antivirus. Ask the person you got the package from for the zip's SHA256
  and compare it:
    In PowerShell:  Get-FileHash .\Visix-1.0.5.zip

Updating from an earlier version
  When it opens, the launcher asks Visix's page on GitHub once whether a newer version is out and
  says so. It downloads nothing by itself. updates = off in launcher.ini turns this off.
  1. Close the game and the launcher.
  2. Copy bin\visix.env somewhere else: it holds the DLSS model chosen and any line you changed.
  3. Extract the new zip over the same folder and let it replace the files.
  4. Put your visix.env back into bin.
  Your saves and settings (the data folder), the NVIDIA files and the prepared shaders stay.

If something goes wrong
  Press "Make a problem report" in the launcher and send the ...-logs-....zip file in the logs
  folder to the person you got the package from. Your Windows user name is removed from it.

Undoing "Crash guard"
  In a PowerShell opened as administrator, in the Visix folder:
    .\bin\larp.exe nv-profile --remove

Removing Visix
  Delete the Visix folder. Your saves are in the data folder; copy it first if you want to keep them.

How much was tested
  Visix was played on two laptops: RTX 5070 Laptop 8 GB (24 GB RAM) and, in an earlier version,
  RTX 3060 Laptop 6 GB (16 GB RAM). Visix Hustler was played on the first only.
  Other cards, more powerful ones included, were not tested. It is not guaranteed to work.

Licence
  Visix is free software (GPL-3.0-or-later) and comes without warranty. It is a modified version
  derived from the code of LarpCeption, larp, Vodka, larp-more-better and other projects.
  Visix Hustler is derived from Darner, whose version of this kind is built on Hustler by CoinTosser
  (VisixHustler\NOTICE.md).
  Full source code: kaynak\visix-kaynak.zip (Visix Hustler: its folder hustler). Credits: CREDITS.md. Licences: lisanslar\
  It has no connection with the maker of the game, Microsoft, NVIDIA or AMD.
