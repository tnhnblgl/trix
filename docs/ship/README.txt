Trix 2.1.1
==========

A clip recorder for Windows, for people whose PC cannot spare the frames.
Trix keeps the last few seconds of your screen in memory and writes them to
a file when you press a key. Capture and encoding run on the GPU, so the
cost to your game is close to nothing, and the app itself stays out of the
way while you play.


NEW IN 2.1.1
------------

  * Two screens of the same size can be told apart. Trix lists each one by
    its model and by where it stands, left or right, top or bottom, and says
    which is the main one. The screen of a laptop is called "Built-in
    screen".

  * With more than one screen, Trix records the one you chose. On some PCs
    it could have been another one. If you picked a different screen to make
    up for that, pick again:  Settings -> Capture -> Monitor.

  * The card on your Discord profile names many more games: Trix now knows
    more than 20,000 by itself, and one that is new on Steam from the day it
    comes out. See YOUR DISCORD PROFILE below.


COMING FROM 1.x
---------------

Your clips, screenshots and settings stay where they are.

If Trix has updated itself, there is nothing left to do. The old programs go
the first time the new window opens. Only trix-ui.exe stays: it opens
Trix.exe now, so that old shortcuts go on working. If you have none, you can
delete it.

If you update by hand, unzip over your old folder or into a new one. Both
work, and "Start with Windows" moves along by itself.

The command-line tool of 1.x, trix.exe, is gone.


GETTING STARTED
---------------

  1. Unzip the Trix folder to where you want to keep it.

  2. Run  Trix.exe.  The first time, it asks which screen you play on.

  3. Press Alt+F10 during your game to save the last 15 seconds.

Closing the window does not stop Trix. It goes on in the tray, beside the
clock. Right-click its icon there and pick Quit to end it.

Windows SmartScreen will probably warn you the first time, because Trix is
not code-signed. "More info" -> "Run anyway".


WHAT IS IN THIS FOLDER
----------------------

  Trix.exe         Trix. While its window is open, Task Manager shows it
                   twice: the window, and the recorder that stays when the
                   window is closed. While a clip is being sent there is a
                   third one, which goes by itself.
  README.txt       This file.


REQUIREMENTS
------------

  * Windows 10 or 11, 64-bit.
  * A GPU with a hardware H.264 encoder -- any Intel, AMD or NVIDIA graphics
    from roughly the last decade qualifies.

No runtime to install. The Visual C++ libraries are linked in.


DEFAULTS
--------

  Replay buffer     15 seconds
  Frame rate        60 fps
  Bitrate           8000 kbps, variable
  Clip hotkey       Alt+F10
  Screenshot hotkey Alt+F8
  Clips folder      %USERPROFILE%\Videos\Trix
  Library limit     off -- Trix never deletes a clip to save space
  GPU priority      low -- your game gets the GPU first
  PC sound          100  (0-200 -- above 100 amplifies)
  Microphone        100  (0-200 -- above 100 amplifies)
  Input device      Windows default
  Start with Windows  off
  Be ready right after Windows starts  off
  Discord presence  on

All of these are in Settings.


WHERE THINGS LIVE
-----------------

  Clips     %USERPROFILE%\Videos\Trix   (changeable in Settings)
  Settings  %APPDATA%\trix\config.toml
  Games     %APPDATA%\trix\games.toml
  Sharing   %APPDATA%\trix\share.toml
  Steam     %APPDATA%\trix\steam.toml   (what Steam has said about new games)


UPDATES
-------

Trix asks github.com once, when you open the app, whether a newer version
exists. It sends nothing about you -- no account, no identifier, no
information about your clips or your PC.

When there is one, a bar appears at the top of the window. Nothing is
downloaded or installed until you click Update. Trix then stops recording
for a few seconds, replaces itself and starts again, keeping your settings
and your clips.

To turn the check off:  Settings -> Updates -> Check for updates.

Trix cannot update itself if you put it somewhere Windows protects, such as
Program Files. It will say so and point you at the download page.

If you ever unzip a newer Trix 2 into a *new* folder rather than letting it
update itself, check "Start with Windows" afterwards. Windows remembers the
old folder. Trix notices this and shows the setting as off; switching it
back on points Windows here.


GAMES
-----

A game can have settings of its own: how many seconds, the frame rate, the
bitrate, the capture method, and how loud the PC and your microphone are.

  1. Start the game, then switch to Trix.
  2. Settings -> Games -> Add a game, and pick it from the list.
  3. Change what you want. Everything you leave alone follows your usual
     settings.

From then on Trix changes over by itself: a few seconds after the game comes
to the front, its settings count, and the top of the window says "Ready" with
the name of the game. After you close it, your usual ones are back. Clips you
save meanwhile are named after the game. You can also add one for its name
alone.

Two things to know. When Trix changes over, the recording starts anew, so the
seconds before that are gone. And Trix knows a game by its program, so
Minecraft Java Edition (javaw.exe) looks the same to it as any other Java
program.

Trix only asks Windows which program is in front, and what its window is
called if that program runs many games, as Java does. It reads nothing from
the game and puts nothing into it.


SHARING TO DISCORD
------------------

Share, on the page of a clip or in its menu, sends the clip to a Discord
channel of yours. Trix has to be told once which one:

  1. In Discord, open the settings of your server, then Integrations,
     Webhooks, New webhook. Choose the channel and copy the webhook's URL.
     This needs the permission to manage webhooks on that server.
  2. In Trix, open Settings -> Sharing -> Discord channel and paste it.
  3. If your server has boost level 2 or 3, choose that below it. Discord
     then takes files of up to 50 or 100 MB. Otherwise it takes 20 MB.

If a clip is too large, you can choose: Trix sends a smaller copy, or only
the part you select. The clip on your disk stays as it is.

Afterwards the page of the clip can open the post, delete it, or copy the
link of the video. Anyone can open that link, even without Discord, but only
for about a day. Press Copy link again for a new one.

You can close the window while a clip is on its way. If you play online,
better wait until the round is over: sending uses your internet connection.

Whoever has the webhook's URL can post to that channel, so treat it like a
password. Windows encrypts it for your account, and Trix never shows it
again. Nothing is sent unless you press Send.


YOUR DISCORD PROFILE
--------------------

While Trix is running, a card on your Discord profile says "Clipping with
Trix". While you play, it names the game and shows its logo. It stays until
you close the game, and can take 15 seconds to change.

Trix knows more than 20,000 games by itself. If you play one from Steam that
is too new for that, Trix asks Steam's store what it is, and keeps the
answer. All it sends is the number the game has in the store, and nothing
about you. If yours is still missing, add it under Settings -> Games, and
the card has the name you give it there.

Trix tells all this only to the Discord app on this PC, and Discord shows it
to the people who can see your activity. To turn the card off:  Settings ->
Trix -> Discord presence. Then Trix does not ask Steam either.


SCREENSHOTS
-----------

Alt+F8 saves a picture of the screen, the way Alt+F10 saves a clip. It goes
to a Screenshots folder inside your clips folder, and onto your clipboard at
the same time, so you can paste it straight into Discord or a chat window
without going to find the file first.

Trix has to be recording. The picture comes off the same live capture the
clips come off, so while Trix is paused there is nothing to take a picture
of, and the key says so rather than doing nothing.

The Shots tab shows everything you have taken. Click one to see it large.

A screenshot plays a different sound from a clip, so you can tell which key
you hit without looking. Settings -> Trix has a switch for it, and the
screenshot hotkey is there too if something else on your PC already owns
Alt+F8.


CLIP SOUND
----------

Trix plays a short sound when it saves a clip, so you know the hotkey worked
without leaving your game. It plays whether or not the Trix window is open.

To use your own:  Settings -> Trix -> Sound file -> Choose...

mp3, wav, m4a and anything else Windows can play will work. Only the first
10 seconds are used. Trix converts your file once and keeps its own copy, so
moving or deleting the original later will not stop the sound.

Reset puts Trix's own sound back. To turn the sound off entirely, use the
Clip sound switch just above it.

There is no volume slider. Use Windows' volume mixer to set how loud Trix
is.


KNOWN LIMITS IN THIS RELEASE
----------------------------

  * No installer yet. Unzip it where you want it. Trix updates itself in
    place, so you only download it by hand once.

  * If Alt+F10 does nothing, something else already owns it -- the NVIDIA
    overlay claims it on many machines. Settings -> Trix -> Clip hotkey lets
    you pick another combination, and the Test button beside it tells you
    whether Trix actually received your key.

  * Trimming is fast mode only. The in point lands on the last keyframe at
    or before where you put it -- about a second's grain in clips Trix
    recorded, and possibly further back in an .mp4 from somewhere else.
    Frame-accurate trimming, for starting on an exact frame, is not in yet.

  * Trix can only clip while it is running, and opening it is what starts
    it. If you would rather have it ready at login, turn on "Start with
    Windows" in Settings -> Trix. That starts the recorder, not the window.

  * Messages from Trix -- an export finished, something that went wrong --
    are not drawn over a video playing fullscreen. They clear themselves
    after a few seconds, so one raised while you are fullscreen is missed
    rather than delayed.


LICENSE
-------

Trix is MIT licensed; the full text is in the source repository below.
What it is built with, and under which licences, is at the end of this file.

Source, issues and newer releases:  https://github.com/tnhnblgl/trix
