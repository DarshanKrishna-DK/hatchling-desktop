<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="128" height="128" alt="Gundu, the Hatchling mascot" />
</p>

<h1 align="center">Hatchling Desktop</h1>

<p align="center">Your Hatchling mascot, living at the edge of your screen.<br />For Windows 10 and 11, and macOS 11 or later (Apple silicon and Intel).</p>

---

Hatchling Desktop puts a small 3D mascot in the bottom right corner of your screen. It idles quietly, looks around now and then, winks, takes a short walk along the edge, naps when you step away for 10 minutes and wakes up when your mouse comes near. Click it and it celebrates. Drag it anywhere and it remembers where you left it.

It starts with **Gundu**, the Hatchling house mascot. If you made your own mascots on [get-hatchling.com](https://get-hatchling.com), pick one in the settings and it moves in.

Hatchling Desktop comes with **Hatchling Lifetime**. The first time it starts it asks you to sign in with your Hatchling account (see [Signing in](#signing-in)). After that it works offline for up to 7 days at a time.

## Install

Download the latest version from the **Releases** page of this repository.

> **About the warnings.** Hatchling Desktop is not signed with a paid Apple or Microsoft certificate. Both systems warn about apps like that the first time you open them. The warning means "we do not know who made this", not "this is harmful". The steps below get you past it once. Updates after that install without the warning.

### macOS

**Recommended: install with one line in Terminal.** Open Terminal (Applications > Utilities) and paste:

```sh
curl -fsSL https://get-hatchling.com/install-mac.sh | bash
```

It downloads the latest universal `.dmg` from the Releases page, checks it, copies **Hatchling Desktop** to Applications and opens it. Files downloaded with `curl` are not marked as downloaded from the internet, so macOS does not show the "could not verify" warning. You can read the script first at the same address.

**Or download it yourself:**

1. Download the file that ends in **`_universal.dmg`**.
2. Open it and drag **Hatchling Desktop** into **Applications**.
3. Open **Hatchling Desktop** from Applications. macOS says it cannot check the app for malware and does not open it. Click **Done**. (Do not click Move to Trash.)
4. Open **System Settings > Privacy & Security** and scroll down to **Security**. Next to the line about Hatchling Desktop, click **Open Anyway**.
5. Enter your Mac login password, click **OK**, and click **Open Anyway** again if asked.

Your mascot appears in the bottom right corner, and a small Hatchling icon appears in the menu bar. You only do this once.

On macOS 15 Sequoia and later, right-click > Open no longer skips this step. The Open Anyway button stays available for about an hour after the blocked launch.

If you are comfortable with Terminal, you can replace steps 3 to 5 with:

```sh
xattr -dr com.apple.quarantine "/Applications/Hatchling Desktop.app"
```

Why the warning appears on a Mac: Apple trusts apps without asking only when the maker pays for an Apple Developer account and sends each version to Apple for checking (notarization). Hatchling Desktop uses the free signature Apple allows (an "ad-hoc" signature), which Apple silicon Macs need to run any app at all, but it does not tell Apple who made it.

Once Hatchling Desktop is signed with an Apple Developer ID and notarized (the release workflow already supports it, see [docs/distribution.md](docs/distribution.md#turning-on-notarization)), the warning goes away completely and the downloaded `.dmg` opens like any other Mac app. The release notes say which kind of build each version is.

### Windows

1. Download the file that ends in **`_x64-setup.exe`**. (An `.msi` is there too if you prefer it.)
2. Open it. If you see a blue box saying **"Windows protected your PC"**, click **More info**.
3. Check that it says Hatchling Desktop, then click **Run anyway**.
4. The installer finishes on its own. It installs just for you, so it does not ask for an administrator password.

Your mascot appears in the bottom right corner, and the Hatchling icon sits in the notification area of the taskbar (click the small arrow if you do not see it).

Why the warning appears on Windows: Microsoft Defender SmartScreen warns about programs that are not signed with a paid certificate and that few people have downloaded yet. The warning fades as more people install each version, but it can return for a while after a new version comes out. If your PC has Smart App Control turned on, or your workplace manages it, Windows may block the installer completely.

More detail, with sources, is in [docs/distribution.md](docs/distribution.md).

## Using it

| You do this | The mascot does this |
| --- | --- |
| Click it | Opens its actions circle (see below) |
| Right click it | Opens the music player |
| Move the pointer onto it | Waves, once for each visit |
| Move the mouse anywhere on the screen | Looks towards the cursor. Head and eyes first, the body turns too when the cursor is far to the side, and it faces you again when the cursor rests |
| Drag it | Moves. Where you drop it is its home, and it always comes back to it |
| Leave the computer for 10 minutes | Falls asleep |
| Move the mouse near it while it sleeps | Wakes up and says hello |
| Drop files or a folder on it | Eats them and shows what it can do with them (see Feed me below) |
| Press Ctrl + Alt + H | Comes over. With files selected, it eats them |
| Nothing at all | Idles, looks around, winks, and now and then takes a few steps out and back home |

Everything else is in the tray menu (Windows) or menu bar menu (macOS):

- **Change mascot…** opens a small window where you paste a mascot id or link from get-hatchling.com.
- **Pick a move** plays any move right away: wave, say hello, bounce, celebrate, cheer, think, look around, wink, take a walk, nap or rest.
- **Sound** turns the little sounds on or off.
- **Watch with me** lets it watch films, series and anime with you (off until you turn it on, see below).
- **Stay here** stops all walking. Your mascot stays where you put it.
- **Calm mode** keeps it to the occasional look or wink, with no walks. It only glances at the cursor with its eyes.
- **Start at login** opens Hatchling Desktop when you sign in.
- **Hide for an hour** tucks it away; it comes back by itself, or choose **Show now**.
- **Move to the corner** brings it back to the bottom right.
- **Check for updates** and **Quit Hatchling**.

Cannot find the tray icon? Open Hatchling Desktop again from the Start menu (Windows) or Applications (macOS) and the mascot comes back. On Windows you can also open the settings window directly with `"%LOCALAPPDATA%\Hatchling Desktop\hatchling-desktop.exe" --settings`.

If your computer is set to reduce motion (Windows: Settings > Accessibility > Visual effects > Animation effects; macOS: System Settings > Accessibility > Display > Reduce motion), the mascot holds still poses, never walks, and does not follow the cursor or wave when you hover.

**Never in your way.** The mascot strolls only when you have been away from the keyboard and mouse for a minute, never near your cursor, and only a few steps from its home before it walks back. Choose how often under **Where it stays** in the settings window: **Never**, **Now and then** or **Often**. Turn on **Stay here** and it does not walk at all.

### The actions circle

Click your mascot and its actions open around it. Ctrl + Alt + H with nothing selected opens the same circle where your cursor is. Pick with the mouse, the arrow keys and Enter, or the number next to an action. Esc closes it.

The circle and the cards it opens stay open while you work in other apps; nothing closes by itself. Click your mascot again to close everything at once: it then goes back to its place. A card's own close button closes only that card, and Esc closes the card in front. While something is open, your mascot stays put: it does not walk, nap or wander off.

- Up to 6 actions sit around the mascot. To start with these are **Stay here**, **Pick files**, **Paste**, **Play music**, **Make** and **Dance**.
- The dots open a list of everything else: Pick folder, Remind me, Focus, Today, Workbench, Clipboard, Screenshot, Wave, Nap, Walk, Watch with me, Wander, Switch mascot, Settings and Hide.
- In the settings window, under **Actions circle**, choose which actions are pinned and their order (drag a row, or use the up and down arrow keys). **Put my most used actions first** sorts the pinned ones by how often you use them. The count stays on this computer and is never sent anywhere.

**Make** creates small things from a few words, with no file needed:

| Make | What you get |
| --- | --- |
| QR code | A QR code of the link or text you type, or of the text you copied. Saved as PNG and SVG, and the picture is copied too |
| Password | A strong password, copied to the clipboard. It is never shown, saved or written to any log |
| Colour pick | Point at any colour on the screen and hold still. You get its HEX, RGB and HSL values; HEX is copied. It reads the one dot under the cursor and nothing else |

Made files go to Downloads or the folder you picked for results. When results go next to the file, they go to `Documents\Hatchling`, as there is no file to put them next to.

**Clipboard** helps with the text you copied. Your clipboard is read once, when you pick Clipboard, and never in the background. The card offers what fits what you copied:

| You copied | What you can do |
| --- | --- |
| JSON | Format it (two spaces) or minify it. Keys stay in their order and numbers stay exactly as written |
| A link | Clean it: tracking parts such as `utm_source`, `fbclid`, `gclid` and `msclkid` are taken out, the rest stays as it was |
| A colour (`#ff5a3c`, `rgb(...)`, `hsl(...)`) | See it, and get it as HEX, RGB or HSL |
| Any other text | Tidy spaces, Sentence case, Title Case, UPPER, lower, or count the words, characters and lines |

Nothing goes back to the clipboard until you click **Copy result**.

**Screenshot** takes a picture of the screen. Your mascot steps out of the way, the screen dims, and you drag over the part you want, or click **Whole screen** (Enter does the same). Esc cancels. The picture is saved as a PNG in `Pictures\Hatchling`, with the date and time in its name, and copied, ready to paste. Your mascot snaps it with a flash and hands you a card: **Open folder**, **Open**, **Copy again**, or drag the card into any app. With more than one screen, each screen gets its own window and you can pick on any of them. To start screenshots from the keyboard, turn on **Take a screenshot with a shortcut** in the settings window under **Screenshots** (Ctrl + Alt + S to start with, and you can change it). It is off until you turn it on. Screenshots work on Windows for now.

### Calendar peek

Your mascot waves and shows your next meeting a few minutes before it starts (1, 5, 10 or 15 minutes, 5 by default): the title, the time, the place, and a **Join** button when the event has a Zoom, Google Meet or Teams link. Join opens the link in your default browser. Each meeting peeks once. While a focus session runs nothing comes up; it waits for the break. If your mascot is hidden, a system notification goes out too.

There is no Google sign-in. In the settings window under **Calendar peek**, paste the private iCal address of your calendar: Google Calendar calls it the secret address in iCal format, Outlook the published ICS link (Publish calendar), iCloud the public calendar link. `webcal://` links work. **Test** shows the next three meetings. Anyone with the address can read the calendar, so it is kept in Windows Credential Manager (on a Mac, in a file only your user account can read, in the app's own folder), shown masked, and never written to the settings file or a log. The feed is read every 10 minutes and when the computer wakes up, on this computer (10 second limit, 2 MB at most); if a read fails the last good copy stays. All-day events and meetings you declined are left out (a declined meeting is only known when the calendar is named after your address, as Google's feeds are).

### Reminders

Pick **Remind me** in the circle. Type what to remember, then pick when: **In 10 minutes**, **In 1 hour**, **This evening 6 PM**, **Tomorrow 9 AM**, or any day and time in the pickers (type a time like `6:30 pm` or pick one from the list). It can repeat every day, on weekdays or every week.

When it is time, your mascot comes out (and wakes up if it was napping), jumps, plays a soft chime if sound is on, and shows the reminder. Snooze it for 5 minutes, 15 minutes or 1 hour, or click **Done**. The card stays until you answer it. If your mascot is hidden, Windows or macOS also shows a notification.

Reminders are kept on this computer only. They survive a restart. A reminder that came due while the app was closed shows the next time it starts, marked as missed. See, change and delete your reminders in the settings window under **Reminders**, or from the tray menu.

### Focus

Pick **Focus** in the circle and choose 25 or 50 minutes, or type your own. Your mascot sits calmly with a focused face: no walks, no waves, no naps. A small ring beside it fills up as the time goes (turn it off in the settings window under **Focus and today**). Open **Focus** again to pause, skip or stop.

When the time is up your mascot cheers and suggests a 5 minute break. The end of the break is told gently. Your focus minutes and sessions are counted on this computer only.

### Today

Pick **Today** in the circle to see your day: focus minutes and sessions, reminders done, files fed, music played and your top music mood. Each evening at 6 PM your mascot shows it by itself. Change the time or turn it off in the settings window under **Focus and today**. Only counts are kept, never file names or window titles, and they stay on this computer.

### Switch mascot

Pick **Switch mascot** behind the dots in the circle. Gundu comes first, then the mascots saved on your account, each with its picture. Pick one and your mascot hatches into the new one. When you pick the mascot for Desktop on get-hatchling.com, the app switches to it the next time it checks your account. A mascot you pick in the app stays until you pick another one on the site.

### Feed me

Drag files or a folder onto your mascot. It opens its mouth as they come near, eats them, and a ring of things it can do opens around it. Pick one with the mouse, the arrow keys and Enter, or the number next to it. Esc gives the files back. When the work is done, the mascot hands you a card: drag the card into any app or folder, or click **Show in folder**.

| You feed it | It can |
| --- | --- |
| One PDF | Shrink it, split it, pick, delete or rotate pages, add a watermark or page numbers, protect it with a password or unlock it, sign it, turn pages into pictures, or copy the text |
| Several PDFs | Merge them, or merge and shrink |
| Pictures (PNG, JPG, WebP, AVIF, GIF, BMP, TIFF, ICO, HEIC) | Shrink, convert, resize, crop to a shape, rotate or flip, strip location and camera info, make a PDF, copy the text in the picture, edit, or frame a screenshot |
| An SVG drawing | Draw it as a PNG at the size you pick, convert it to the other picture kinds, or put it in a PDF |
| A video: MP4, MOV, M4V, AVI, MKV, WebM, WMV (Windows) | Shrink it, make it an MP4, trim it, make a GIF, or get the sound |
| A sound file: MP3, M4A, AAC, WAV, FLAC, OGG, Opus, WMA (Windows) | Convert it to MP3, M4A, WAV or FLAC, or trim it |
| A Word file (DOCX) | Make it a PDF, plain text, Markdown or a web page |
| A PowerPoint or Excel file (PPTX, XLSX) | Make it a PDF |
| A table or data file: CSV, TSV, XLSX, XLS, ODS, JSON, YAML, XML | Convert it to the other kinds where that makes sense, for example CSV to Excel, Excel to CSV, JSON to YAML or XML to JSON. A JSON file can also be laid out so it is easy to read |
| Text, Markdown or a web page (TXT, MD, HTML) | Make it a PDF, or turn it into one of the other two |
| A folder | Zip it, show what takes the space, find duplicate files |
| A ZIP, 7z, TAR, TAR.GZ or GZ file | Open it into a new folder |
| Anything | See a File info card (kind, size, dates, checksum), zip it or pack it as .tar.gz, copy its path |

The ring shows the 7 most useful actions first. **More** shows the rest. What the ring offers depends on what the file really is, not on its name.

**Convert picks.** Convert shows the kinds that make sense for the file, so a picture is never offered as a spreadsheet. A favicon (ICO) holds the picture at 16, 32, 48, 64, 128 and 256 pixels.

**Office files.** Word, PowerPoint and Excel files become PDFs with the converter built into Hatchling, which needs nothing else. When Microsoft Office or LibreOffice is on the computer, **Exact PDF** asks it for a copy that looks exactly like the original. Old .doc, .xls and .ppt files need one of those two; without them, the mascot says so.

**HEIC photos** from phones open with the HEIF Image Extensions that Windows uses for the Photos app. If they are missing, the mascot says which free extension from the Microsoft Store to add. The same goes for AVIF pictures and the AV1 Video Extension.

Video and sound use the encoders that come with Windows (Media Foundation), so there is nothing extra to install. Video kinds that Windows cannot read, such as some MKV and WebM files, get a plain message. They are not ready on macOS yet.

**The workbench.** Three tools need more room than a ring, so they open in their own window: **Sign** a PDF (draw or type a signature, drag it into place, and keep it on this computer for next time), **Frame** a screenshot (background colour or gradient, room around it, round corners, a shadow) and **Edit** a photo (crop, turn, flip, brightness, contrast, colour and a few filters). Open it from the ring after feeding a PDF or a picture, or choose **Workbench** in the actions circle. Ctrl + S saves, Alt + 1 to 3 changes tool, Esc closes the window.

Good to know:

- **Your files are never changed.** Each result is a new file with a new name. Under **Save results** in the settings window, choose where results go: **Next to the file** it came from, **Downloads**, or **Pick a folder**. The card says which folder each result is in.
- **Everything is done on your computer.** No file is sent anywhere. Reading text in pictures and PDFs uses the reader that comes with Windows.
- Big jobs show a ring that fills up. Click the small cross to stop one. A stopped job leaves nothing behind.
- If something goes wrong, the mascot coughs the file back up and says why.
- On macOS, **Copy text** and **To pictures** are not ready yet.

**The shortcut.** Press **Ctrl + Alt + H** (Control + Option + H on a Mac) anywhere:

- With files selected in Explorer or Finder, the mascot hops over and eats them.
- With nothing selected, it comes back (also when it was hidden), waves, and opens its actions circle.
- On Windows the same key also **starts Hatchling** when it is closed. Windows keeps the key on the Start menu entry. This starts working after you have opened Hatchling once and closed it with **Quit Hatchling**. Opening Hatchling Desktop again from the Start menu calls the mascot in the same way.
- On a Mac the key works while Hatchling is open. To open it from the keyboard, use Spotlight (Command + Space, type Hatchling), or make a shortcut in the Shortcuts app with the action **Open App**, choose Hatchling Desktop, and give it a key. The first time you use the shortcut with Finder, macOS asks whether Hatchling Desktop may control Finder; it needs that to see which files you selected.

You can change the key, or turn it off, in the settings window under **Feed me**.

**Send to (Windows).** Turn on **Add Hatchling to Send to** in the settings window. Then right click any files in Explorer, choose **Send to**, then **Hatchling**. This also starts the app if it is closed.

### Watch with me

Turn on **Watch with me** in the tray menu or in the settings window (**Change mascot…**). When a film, series or anime plays, your mascot sits at the bottom of the screen, turns towards the video and watches. It reacts to what is going on: it laughs at funny scenes, cries at sad ones, gasps at explosions, gets nervous or scared when the music turns scary, shows some love during tender moments, claps and cheers with a crowd and dances when the music has a beat. Most of the time it just watches.

Pause the video and it gets cross, walks to the middle of the screen and stomps around with a sign showing a play button until you press play. Then it cheers and goes back to its seat. Leave it paused for about a minute and a half and it gives up: it gets bored, yawns and falls asleep, and wakes up when the video plays again. In calm mode, or with reduced motion, it stays where it is and shows all of this with its face.

**What it listens to, and where that goes.** It checks the system's media controls (the same ones the media keys and the volume flyout use) to see whether something is playing, and its title. While something plays, it listens to the sound your computer plays and sorts it into kinds of sound (laughter, crying, music, applause, explosions and so on) with [YAMNet](https://github.com/tensorflow/models/tree/master/research/audioset/yamnet), a small open model that runs inside the app. Everything happens on your computer. Nothing is recorded, saved or sent anywhere, and nothing is analysed while nothing plays.

- **Windows 10 and 11:** works with videos in Chrome, Edge, Firefox and other browsers (YouTube, Netflix, Crunchyroll, Prime Video and other sites that use the browser's media controls), and with apps such as VLC, Media Player, Films & TV and the Netflix app. No permission is needed. Music players such as Spotify are ignored.
- **macOS:** whether something plays comes from Now Playing, read through the open source [mediaremote-adapter](https://github.com/ungive/mediaremote-adapter), because macOS 15.4 and later only let Apple's own programs read Now Playing directly. To hear the sound, macOS asks for the **Screen Recording** permission (System Settings > Privacy & Security > Screen & System Audio Recording). Only the sound is used. If you say no, your mascot still watches and protests when you pause, but it cannot react to scenes.

What it cannot do: it hears the sound, it does not see the picture, so a silent scare or a quiet joke goes past it. Sound from other apps playing at the same time (a call, a game) mixes in. A video that does not report itself to the system's media controls is not noticed. It is a guess from sound, so now and then it laughs at the wrong moment, like the rest of us.

### Notice what I do

Off until you turn it on in the settings window. Your mascot then reacts, now and then, to the kind of app you are using:

- **Code editors and terminals** (VS Code, Visual Studio, JetBrains IDEs, Windows Terminal and others): a focused look.
- **Music apps** (Spotify, Apple Music and others): headphones on and a little sway.
- **Calls** (Zoom, Teams, Webex, Skype): it keeps quiet. No sounds, no moves of its own, and it gets a little smaller until the call app is no longer in front. A call in a browser tab cannot be told apart from other browsing, so it does not count.
- **Design tools** (Figma, Photoshop, Illustrator, Blender and others): a curious look.
- **Games**: one cheer when a game comes to the front.
- **Video players** (VLC, Media Player and others): it watches along for a moment. Films in a browser count only with Watch with me.

Each kind has its own switch. Reactions are rare: at most one when you switch apps, none within 20 seconds of the last one, and nothing while you are away. With **Pick the music mood from what you do** on, Hatchling's music picks Focus while you code, Chill while you design and Energy while you play, from the next track on.

**What it looks at.** Only the name of the program in front (for example `code.exe`), checked about twice a second on this computer. Window titles and what is on your screen are never read. Nothing is saved or sent anywhere: it keeps only the name of the app in front right now, in memory. It works on Windows for now.

### Music with your mascot

Right click your mascot (or choose **Play music** in its actions circle, or **Music player…** in the tray menu) and a small player opens beside it. From the circle, the music starts and the player opens with one click. Press play and your mascot puts on headphones, bobs to the beat and hums the tune, with its mouth moving on every sung note.

**66 tracks in 11 moods.** Each mood is its own kind of music, not one sound with a new name:

| Mood | What you hear | Tempo |
| --- | --- | --- |
| Focus | Quiet piano over a steady pulse, no drums | 64 to 80 bpm |
| Deep work | Drones and slow pads, with no tune to follow | 60 to 70 bpm |
| Chill | Lofi hip hop: swung drums, electric piano, vinyl crackle | 70 to 82 bpm |
| Rainy | Soft piano in minor keys, with rain on the window | 60 to 74 bpm |
| Sunny | Finger picked guitar in bright major keys | 100 to 114 bpm |
| Happy | Bouncy pop funk with a popping bass and claps | 104 to 120 bpm |
| Late night | A small jazz band: brushes, a walking bass, a saxophone | 66 to 92 bpm |
| Sleepy | Slow pads and a music box, very soft, no drums | 50 to 60 bpm |
| Energy | Four on the floor, to get you moving | 120 to 128 bpm |
| Classical | Solo piano: a waltz, a minuet, a study, a nocturne, a prelude | 60 to 132 bpm |
| Synthwave | Eighties synths for a night drive | 88 to 116 bpm |

Every track is two to four minutes long and has a shape: an intro, sections that change every eight bars, a quiet middle and an ending.

**The player** works like the players you know:

- **Progress bar.** It shows where you are and how long the track is. Drag it or click it to move through the track.
- **Repeat** goes through three states: off (the list plays once and stops), all (the list starts again) and one (the track that is on plays again).
- **Shuffle** plays the list in a mixed order; every track is heard once before any comes round again.
- **Previous** goes back to the start of the track. In the first three seconds it goes to the track before.
- **Track list.** The tracks of the mood with their lengths. Click one to play it, and give a heart to the ones you want in **Liked**.
- **Keys**, while the player is open: Space plays and pauses, Left and Right move five seconds, Up and Down change the volume, Ctrl + Left and Ctrl + Right go to the previous and next track, S is shuffle, R is repeat and L is like. Every control can also be reached with Tab.
- Your volume, mood, repeat, shuffle, likes, the last track and your place in it are remembered on this computer.

More about it:

- **Made on your computer.** Every track is written and played by the app from a short recipe (a seed and a few choices), so nothing is downloaded or streamed, there is no account and no music service behind it. The same track has the same notes every time.
- **Sing along.** Your mascot sings the tune without words. Turn it off and an instrument plays the tune instead: a saxophone at night, a whistle on a sunny day, a piano when you focus.
- **Settings** (in **Change mascot…**): volume, singing, repeat, shuffle, and the ambience (rain, cafe, vinyl crackle only, or none).
- **Save as audio file** writes the current track as a WAV file wherever you choose.
- **Other players.** When Spotify, a browser or another player plays music, your mascot puts on headphones and moves along. The mini player shows the song and has play, pause and next for it. This uses the system's media controls (the same ones your media keys use), needs no sign in, and the song name goes nowhere. You can turn it off in the settings. Hatchling does not stream music from Spotify or any other service.
- **Media keys (Windows).** While Hatchling music plays, it shows in the system's media controls with the track name and Hatchling, and the keyboard's play and pause, next and previous keys steer it. After a pause the keys stay with Hatchling for two minutes, so play brings the music back; after that, and whenever Hatchling music is off, the keys belong to your other players again.

The player stays open while you use other apps. It closes with its close button, with Escape, or when you click or right click your mascot again.

### Using your own mascot

1. Make and save a mascot on [get-hatchling.com](https://get-hatchling.com).
2. In Hatchling Desktop, open **Change mascot…**. The mascots saved on your account are listed under **Your mascots**. Click one and it is on your desktop. Click **Gundu** to go back.

You can also paste a mascot id (or the embed snippet, or any link that contains the id), wait for the preview, then click **Use this mascot**.

Your mascot loads from the same public address the web embed uses, so it follows the same plan rules: mascots on the Free plan show the Hatchling mark and the "Made with Hatchling" badge, exactly as they do on a website. If you are offline, the app shows the last copy it saw (with the mark) and tries again later.

### Signing in

Hatchling Desktop is part of Hatchling Lifetime, so it needs to know who you are.

1. Start the app and click **Continue in your browser**. Your browser opens get-hatchling.com.
2. If the browser is not signed in yet, sign in right on that page, with Google or with email. Then the page shows who is signed in and what the app gets (your name, your plan and your saved mascots). Click **Allow Hatchling Desktop to use your account**. For another account, click **Use another account** first. The app never sees your password.
3. Come back to the app. It says **Checking your licence…** for a moment. On Lifetime your mascot appears. On another plan the app says **Hatchling Desktop comes with Hatchling Lifetime.** with **Get Lifetime**, **Use another account** and **Sign out**, and it opens by itself soon after you get Lifetime.

What to know:

- **Where the sign-in is kept.** In Credential Manager on Windows. On a Mac, in a file only your user account can read (Application Support/com.get-hatchling.desktop/secrets), because the free build is signed ad hoc and the Keychain would ask again after every update. Not in the settings file, and not in the web view.
- **Offline.** The app asks get-hatchling.com for your plan when it starts and every few hours. Without a connection it keeps working for 7 days after the last answer, then asks you to connect.
- **Signing out.** Click the tray icon, then **Sign out**. To sign a computer out from somewhere else, open **Dashboard > Desktop** on get-hatchling.com and click **Sign out** next to it. You can be signed in on 5 computers at once.
- **What is sent.** The name of your computer (shown in that list so you can tell devices apart), and the sign-in tokens. Nothing about your files, your screen or what you do.

## Local hook (for Claude Code, scripts and other tools)

Hatchling Desktop listens on your own computer only (`127.0.0.1`), so other programs can make the mascot move. Every request needs a secret token.

The port and token are saved in the app's `config.json`:

- Windows: `%APPDATA%\com.get-hatchling.desktop\config.json`
- macOS: `~/Library/Application Support/com.get-hatchling.desktop/config.json`

They are also shown, with a copy button, in **Change mascot…** under **Local hook**. The port is `47815` unless something else was already using it.

```sh
curl -X POST http://127.0.0.1:47815/move/celebrate -H "x-token: YOUR_TOKEN"
curl http://127.0.0.1:47815/status -H "x-token: YOUR_TOKEN"
```

| Request | Answer |
| --- | --- |
| `POST /move/<name>` | `200 {"ok":true,"move":"celebrate"}` |
| `GET /status` | `200 {"ok":true,"app":"Hatchling Desktop","version":"0.1.0","hidden":false,"moves":[...]}` |
| Missing or wrong `x-token` | `401` |
| Unknown move | `404`, with the list of moves |
| More than one move in 150 ms | `429` |
| Request sent from a web page (has an `Origin` header) or to a host name other than `127.0.0.1` or `localhost` | `403` |

Moves: `idle`, `welcome`, `wave`, `bounce`, `celebrate`, `think`, `loading`, `success`, `error`, `sleep`, `look`, `wink`, `walk`, and the expressions `watch`, `laugh`, `cry`, `shocked`, `scared`, `nervous`, `awe`, `love`, `shy`, `cheer`, `clap`, `dance`, `angry`, `protest`, `yawn`, `bored`.

Making a new token in the app stops the old one from working at once.

### Example: Claude Code hooks

The `hooks/` folder has two small scripts that read the port and token for you: `hatchling-move.sh` (macOS) and `hatchling-move.ps1` (Windows). They exit quietly when the app is not running.

Add this to `~/.claude/settings.json` to have your mascot think while Claude works and celebrate when it finishes (macOS paths shown; use `powershell -NoProfile -File C:\\path\\to\\hatchling-move.ps1 celebrate` on Windows):

```json
{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "/path/to/hooks/hatchling-move.sh think" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "/path/to/hooks/hatchling-move.sh celebrate" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "/path/to/hooks/hatchling-move.sh wave" }] }]
  }
}
```

## How it works

- **Tauri 2** (Rust with the system web view: WebView2 on Windows, WKWebView on macOS). The installer is a few MB, not a bundled browser.
- **Rendering** uses the published [`get-hatchling`](https://www.npmjs.com/package/get-hatchling) package: its `<hatchling-mascot>` web component and 3D engine are bundled into the app, so nothing loads from a CDN. The network calls are to get-hatchling.com only: `/api/public/mascots/<id>` when you choose your own mascot, and `/api/desktop/token` and `/api/desktop/me` for signing in and for your plan.
- **Signing in** is done in Rust (`src-tauri/src/access.rs`): a loopback sign-in in the browser with PKCE, the session in Credential Manager (a private file on macOS), and an answer about the plan that the site signs (Ed25519) and the app checks with a built-in public key, for this session and this request only. While nobody on Lifetime is signed in, the mascot's window stays hidden and the app refuses every command a page could send.
- **Clicks go through the empty part of the window** (`src-tauri/src/hit.rs`, `src/hit.ts`): the page reads which pixels of the frame are the mascot, and the app lets the mouse through everywhere else, so only the mascot itself and its badge can be clicked, dragged or hovered.
- **Low CPU when idle.** The 3D view runs at full frame rate only while something moves (a move, a walk, the pointer over the mascot). The rest of the time it steps at a low frame rate, slower still while asleep, and it stops completely when hidden or when motion is reduced.
- **The window** is transparent, frameless and always on top. On macOS, transparency uses `macOSPrivateApi`, which is allowed for apps outside the Mac App Store.
- **Updates** use the Tauri updater. Every update is checked against our own signing key (minisign) before it installs. This is separate from Apple and Microsoft signing and works without them.

- **Watch with me** runs in one background thread that only does real work while a video plays: it asks the media controls twice a second, captures system audio (WASAPI loopback on Windows, ScreenCaptureKit on macOS), turns it into 16 kHz mono and runs YAMNet every half second. YAMNet runs in plain Rust (no ML runtime): the official weights with batch norm folded in, stored as 8-bit integers (3.8 MB, `scripts/yamnet-convert.py`). A small rule set turns the sound scores into reactions, with smoothing, cooldowns and some chance, so the mascot reacts when something clearly happens and otherwise watches. Third-party notices are in `src-tauri/models/THIRD-PARTY-NOTICES.md` and ship with the app.

- **Music** is plain Web Audio in the mascot's window (`src/lofi/`): no samples and no audio files. A composer (`compose.ts`) turns each recipe into notes. Every kind of music has its own form and its own way with each part: lofi follows the kick, jazz walks its bass, a waltz goes oom pah pah, a dance track builds and drops. A small synth (`synth.ts`) plays them with built in nodes only: FM and wavetable keys, a grand piano, plucked strings, a reed, a formant voice, drum kits, a delay line reverb, tape wobble, vinyl crackle, a limiter and a ceiling under full scale. Notes are scheduled about a second ahead by a slow timer, there is no JavaScript per sample, and the audio stops completely when you pause. A song is the same list of notes every time, so seeking is exact: the engine starts a new performance from the place asked for and fades the old one out. Saving a track renders it offline with the same code.
- **Tuning and tests.** `npm run test:music` checks the queue (repeat, shuffle, previous), seeking (the notes after a seek are the notes of the whole track, at the same moments), the composer and what each mood promises (tempo, keys, instruments, length). `node scripts/lofi-render.mjs --out <folder>` renders tracks to WAV in headless Chrome (with `npx vite --config scripts/lofi-lab.config.ts` running), and `node --import ./tests/ts-hooks.mjs scripts/lofi-loudness.mjs --dir <folder> --write` measures them with ffmpeg and writes the loudness trims (`src/lofi/gains.ts`), so every track of a mood plays at the same loudness. `node scripts/lofi-cpu.mjs` plays tracks with the real engine in headless Chrome and prints what that costs, and `node scripts/lofi-seek-check.mjs` checks on rendered audio that a seek lands where it should.

## Building it yourself

You need Node.js 20 or later and Rust (stable). On Windows, WebView2 is already part of Windows 10 and 11.

```sh
npm install
npm run tauri dev      # run with live reload
npm run tauri build    # installers in src-tauri/target/release/bundle/
npm test               # Rust unit tests (config, local hook, Watch with me)
```

A local build without the updater key prints a warning about `TAURI_SIGNING_PRIVATE_KEY` and skips the update signature. That is fine for testing. To sign locally, set `TAURI_SIGNING_PRIVATE_KEY` to the contents of `.secrets/updater.key` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` to the contents of `.secrets/updater.key.password`.

`node scripts/make-icons.mjs` renders Gundu with the real 3D engine in headless Chrome and regenerates every icon.

## Releasing

See [Publishing a release](docs/publishing.md).

## License

Not chosen yet. Hatchling, Gundu and the Hatchling mark belong to Hatchling. The bundled `get-hatchling` package is MIT licensed.
