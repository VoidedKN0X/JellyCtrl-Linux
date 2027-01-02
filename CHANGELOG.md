# Changelog

What changed in each release of JellyCtrl for Linux, newest first. Every release on the [Releases page](https://github.com/VoidedKN0X/JellyCtrl-Linux/releases) has the same notes, with the download and its SHA-256.

This file follows the release list in the app's AppStream metadata (`data/com.vknxworks.JellyCtrl.metainfo.xml`), which is what GNOME Software shows.

## v1.0.40 (2027-01-02)

**Fixed**

- With the phone on its side and the keyboard open there is only a low strip left for the app. The field you type in now stays in sight there in more cases, also with very large text
- When a server sends the app on to another server, that one is no longer told the address the app came from
- A newer library for the connection with the phone's keyring, where the app keeps its keys

Tested on a PC with the phone's system and a made-up server: a film marked as watched, changed and deleted, a user renamed and deleted; 400 starts with and without a PIN. On a Fairphone 6: the update from 1.0.39 with a PIN, the sign-in kept, a wrong and the right PIN, five starts while locked. Not tried: a real Jellyfin server.

## v1.0.39 (2027-01-01)

- Now playing: with very large text and a small window the cover shrank to a dot. It now keeps a readable size, and the note shown for an album without a cover is bigger
- Server settings: "Not set" beside the name of a field goes away while there is something in it, also for a screen reader

Seen on a PC with the phone's system, with a made-up server: the page with long names in three text sizes on four window sizes; two settings pages, typed in and emptied again, in English and in German with twice the text size; 40 pages in German and French on a screen of 360 points; 400 starts. On a Fairphone 6: the update from the version before with a PIN, a wrong and the right PIN, and two more locked starts. Not seen on the phone itself: these two pages

## v1.0.38 (2027-01-01)

**Fixed:** **Server settings that Jellyfin leaves out of its answer while they are empty can now be filled in.** They were missing from the app's pages: the login message and the style sheet under Branding, the folders for recordings and the program that runs after a recording under Live TV, the folder for transcoding and the one for fonts, and the cache folder. They are only sent once something is typed there.

- The path of Jellyfin's encoder is only shown now. The server refuses every save that changes it.

Tested on a PC with the phone's system and a made-up server: the folders for transcoding, recordings and the cache and the login message filled in, one of them emptied again, and everything the server got compared; all pages in German with large text. On a Fairphone 6: the update from 1.0.37 with a PIN, a wrong and the right PIN, and locking again. Not tried: a real server, and the other settings of this list.

## v1.0.37 (2027-01-01)

**Fixed:** **An age limit can be taken away again.** Once "Highest age rating" or "Highest age sub-rating" had a number in a user's rights, the field couldn't be emptied any more, so an age limit set in the app stayed until you changed it elsewhere. Now an empty field means "not set". The same goes for the days of the Live TV guide and of the activity log.

- While one of these was not set, a number you typed was sent as text, and letters were taken without a word. Now it's sent as a number, and anything else is marked in red and not saved.
- These fields are also shown when the server leaves them out because they're empty (the sub-rating from Jellyfin 10.11).
- Found by reading: when the days of the activity log weren't set, saving any other general setting would have set them back to 30 on the server. They stay unset now.
- A setting without a value that JellyCtrl doesn't know is shown as "Not set" and stays as it is.

Tested on a PC in the phone's system with a stand-in server that answers as Jellyfin 12 and 10.10 do: 12, emptied, 0 and wrong texts, with everything else in the user's rights unchanged after each save; the log's days left unset while the server's name was changed; all pages in German with larger text; a damaged and a missing lock file. On a Fairphone 6: the update from 1.0.36 with a PIN, a wrong and the right one, locked again when covered. Not tried: what a real server does with it, or did with the text.

## v1.0.36 (2027-01-01)

**Fixed:** **"Now playing" fits the screen with larger text.** In German, and with other long words, the screen was wider than the phone and its right edge was cut off. The buttons for the lyrics and the next songs now stand below each other where they don't fit side by side, and so do "Play" and "Details" on the start page, which broke in the middle of a word.

- Long German words break where a syllable ends.
- A file read at the very moment it is saved for the first time no longer counts as damaged.

Tested on a PC with the phone's system and a made-up server: the start page and a song with very long names playing, in German and French, on a narrow screen with normal and larger text; a missing and a damaged lock file. On a Fairphone 6: the update from 1.0.35 with a PIN, a wrong and the right PIN, and locking again. Not tried: a real server.

## v1.0.35 (2026-12-31)

**Fixed:** **A new sort name is taken over.** "Edit metadata" sent the sort name in a field that Jellyfin only fills in itself, so the server kept the old one without a word. It now goes where Jellyfin reads it, and emptying it brings back Jellyfin's own.

- A release date that is no date (like 1.5.2020) is marked in red and not saved; it has to be year-month-day, like 2020-05-01.
- After an edit the page behind the editor shows the new title, year and rating as soon as the server answers and stays where you had scrolled to; the library, too. A deleted film leaves the library and the search results, and marking something watched shows on its card there.
- The user list shows a new name or a deleted user as soon as you come back to it.

Tested on a PC with the phone's system against a stand-in server that takes over the sort name as Jellyfin does: sort name set, emptied and left alone, a wrong and a right date, title and rating changed with the film page and the library behind them, a slow server, a film and a user deleted, a user renamed. On a Fairphone 6: the update from 1.0.34 with a PIN, a wrong and the right PIN, a title, a sort name and a date edited with the new title on the page, and locking again.

## v1.0.34 (2026-12-31)

**Fixed:** **A jump in some films no longer stops the picture.** On the Fairphone 6 the phone's video decoder can't take a jump in every film: any VP9 film, an HEVC film in 4K, and small H.264 films of a simple kind, as many websites and apps make them. The picture then stood still or the film ended with an error. JellyCtrl now starts such a film again at the new place, with the same sound, subtitles and speed.

**Numbers in the server's settings and in "Edit metadata".** A rating typed with a comma, like 8,5, was sent as empty, so the old rating was lost, and so was a year with a letter in it. In the server's settings a number that you emptied or mistyped could be saved as one of the keys you typed on the way, and so could one in a user's rights. This was so in every version from 1.0.0 to 1.0.33. Now a comma is a decimal point, a text that is no number is marked in red, and nothing is saved until it's right. Emptying a rating or a year still removes it. If you changed numbers in the server's settings, a user's rights, or a rating or year in JellyCtrl, look at them once on your server's own web page.

After a window to save a file, the app could now and then close by itself; that is fixed. In large text, a page that was open while the phone was on its side fits the screen again afterwards.

Tested on a Fairphone 6 with a made-up server and made-up films: jumps forwards and back in films of these kinds, playing and paused, with a second sound track, subtitles and 1.5 times the speed; the update from 1.0.33 with a PIN, a wrong and the right PIN. On a PC with the phone's system: the numbers and lists typed key by key, emptied and mistyped, with what the server got read back, in the server's settings, a user's rights and "Edit metadata"; every settings switch changed and still there after a restart; 400 starts with and without a PIN. Not tried: a real Jellyfin server.

## v1.0.33 (2026-12-31)

"Forgot PIN?" now erases only once your phone's keyring is open. The keyring can ask for its password first, and that question can stay up for two minutes; before, your server and settings were already deleted while it waited (found by reading). Close the question, leave it unanswered or answer the phone's own question with no, and nothing is touched: the page says the lock is still on. On the page of a user of your server, what that person may do now has proper names in English, Dutch, French and German; before, they were the server's own English field names. "Save changes" and "Set password" stand under each other when they don't fit side by side; before, that page was wider than a narrow screen in German and French. Checked on a Fairphone 6 with made-up data and a test build of the same code: updated from 1.0.32 with a PIN, a wrong PIN refused, the right one opens, five locked starts in a row, and "Forgot PIN?" to its end. On a PC with the phone's system: every file compared before and after for each of those answers, and the pages in German and French on a window 360 px wide; saving a user's rights sends exactly the same as 1.0.32.

## v1.0.32 (2026-12-30)

**Turning the app lock off:** a sign-in that was renewed at that very moment could be lost, and JellyCtrl then asked to sign in again. Seen in 1.0.31 on a PC with the phone's system, with the turning off slowed down. What is saved while the lock goes off now stays readable, and if the lock stays on after all, the sign-in is locked up again.

**Music that hangs:** when the server stopped sending just as you moved to another place in a song, JellyCtrl could wait at that place forever. Now it says that the song can't be played and goes on to the next one. Seen on a PC with the phone's system, with a made-up server that stops sending.

**Very large text:** the hints in empty fields get smaller letters instead of being cut off, long names of fields in the server's settings stand above the field, and of tabs and filters the chosen one is always in view.

**Screen readers:** the fields of "New user", of a library's options and of the server's settings are read out with their name, and the Tab key goes from field to field.

**German, French and Dutch:** numbers are written with a comma, and German dates with their dot ("29. Dez. 2026").

Tested on a PC with the phone's system and a made-up server: 60 pages, menus and small windows, light and dark, in normal and in very large text, in English, German and French, upright and on its side, and with very long names; a sign-in renewed while the app lock was being turned off, and with the lock staying on; the keyring shut, refused, and opened later, with and without a PIN, and with the newer keyring service oo7, new and moved over; the PIN page with a keyboard and by touch, "Forgot PIN?" refused and agreed to; a film and a song whose server stops sending while you move through them; 400 starts, half of them locked. On a Fairphone 6, with the same made-up server: the update from 1.0.31 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Jellyfin server, the phone's own password prompt and fingerprint reader.

## v1.0.31 (2026-12-30)

**The phone's keyring still shut** (after a start without its password, for example unlocked by finger): JellyCtrl says it is waiting, you can type the password at leisure, and your sign-in and downloads come back by themselves. "Start empty" is no longer offered there, so the list of downloads can't be emptied by mistake. A PIN typed in that time waits for the keyring and says so, instead of failing.

**The sign-in gone from the keyring** (for example after the keyring was emptied): JellyCtrl says so and fills in the address and your name, so only the password is missing. Your downloads and the places in films you were at stay, and are there again after signing in. Until now the page looked as if JellyCtrl was new.

**Fixed: black text in the TV guide.** In the dark look, the programme that is on now was black on a dark card.

**On its side and with music playing,** the last rows of every page can be reached: the mini player and the tab bar no longer lie over them, and "Now playing" shows its buttons instead of a tiny cover.

**Names of fields are whole.** In the server's settings many were cut, in normal text too, such as "Local network subnets (comma separated)". In very large text they stand above the field. Titles of pages and of small windows go on in the next line instead of being cut.

Tested on a PC with the phone's system and a made-up server: 60 pages, menus and small windows, light and dark, in normal and in very large text, in English, German and French, upright and on its side; the keyring shut, refused, and opened after 25 seconds, with and without a PIN, with the list of downloads there again; the PIN page with a keyboard and by touch, "Forgot PIN?" refused and agreed to; 400 starts, half of them locked. The sign-in taken out of the keyring, signed in again, and a real "Sign out", also with a second account. Covered only by the app's own tests, not tried by hand: a download queued before the list could be read. On a Fairphone 6, with the same made-up server: the update from 1.0.30 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Jellyfin server, the phone's own password prompt and fingerprint reader.

## v1.0.30 (2026-12-30)

**Fixed:** in the Live TV guide a channel with a long name made the page wider than the screen. The name now goes over up to three lines.

**Fixed:** with large text in German, the buttons of the sheet where you choose a folder for a library were partly off the screen.

**Fixed:** a damaged picture from the server could keep the phone busy until JellyCtrl was closed. JellyCtrl now leaves such a picture out. For the same reason it doesn't show JPEG XL pictures or drawings (SVG) any more; a photo of that kind says "JPEG XL pictures can't be shown".

**Fixed:** with the phone on its side, "Wrong PIN" was out of sight when you had scrolled down to the last digits. The page now goes back to its top after a wrong PIN.

**Better:** long page titles may take three lines before they are cut.

Checked on a PC with the phone's system and a made-up Jellyfin server: 41 pages in German and French with large text and with long names; damaged pictures on the home page, a series, the playing music, favourites and in the photo viewer; the lock page on its side; 400 starts one after another, half of them with the app lock on and half on one processor core. On a Fairphone 6: updated over 1.0.29 with an app PIN, and "Forgot PIN?" refused and confirmed with a stand-in for the phone's question. Not tried: a real Jellyfin server, damaged pictures on the phone itself, the phone's own password question with a real password, and a real finger on the screen.

## v1.0.29 (2026-12-30)

**Fixed: long titles stay on the screen.** A long title without spaces, of a film, an album or a track, made some pages wider than the screen in normal or very large text. Such titles now go on in the next line. In light mode the pictures no longer fade into grey at the bottom.

**The app lock.** With a keyboard, Enter gives your PIN also when a digit button has the focus; before, it typed that digit. After "Forgot PIN?" and Cancel you can type at once. And "Forgot PIN?" erases nothing any more if you opened the app with your finger while your phone was still asking for its password.

Tested on a PC with the phone's system and a made-up server: the pages with long names in normal and very large text, the pages in German and French in very large text, the PIN page with a keyboard, the PIN page and its questions in German and French in very large text upright and on its side, "Forgot PIN?" refused, agreed to, and agreed to after the app was opened by a made-up fingerprint. On a Fairphone 6: the update from 1.0.28 with a PIN, a wrong and the right PIN, "Forgot PIN?" refused, five starts while locked. Not tried: a real Jellyfin server, the phone's own password prompt and fingerprint reader.

## v1.0.28 (2026-12-29)

**Fixed: JellyCtrl answers a finger where it only answered a mouse.** You can go forward and back in a film by dragging across it, turn from one photo to the next with a swipe, and move a song in "Up next" by holding and dragging it. A page also scrolls when your finger starts on a text that can be marked, like the file details of a film; before, it stood still and marked the text. Holding a card that is only half in sight opens that card's menu, and a tap right beside the tabs at the bottom reaches what lies under it. The field you type in stays in sight when the window is low or the text is large. Subtitles that arrive after you have left the player no longer change anything. The settings page gives its memory back when it's drawn anew: after 24 times JellyCtrl held about 1.9 MB more, now 0.5 MB. Tested on a PC with the phone's system, a simulated finger and a made-up server: all of this, and 100 starts in a row. On a Fairphone 6: the update from 1.0.27 with a PIN, a wrong PIN refused, holding and opening a card, locking and unlocking. Not tried: a real Jellyfin server, a real finger on the phone, and turning the phone itself.

## v1.0.27 (2026-12-28)

**Fixed: a long description stays whole while you edit it.** On the page "Edit metadata" its end could be cut off after turning the phone. The button on the player's error page can be read in the light look too. "No libraries yet" shows its whole text when the phone is on its side. In large text the answers of a question and long lines are whole. The app lock's PIN is kept more carefully: when the phone's storage is full or its keyring doesn't take a new PIN, JellyCtrl says so and your old PIN keeps working, and your PIN and sign-in stay when the phone's keyring service, gnome-keyring, is replaced by its successor oo7. A rare case in which the app wouldn't have opened is gone; it was found in another Ctrl app and never seen in JellyCtrl. Tested on a PC with the phone's system and a made-up server: all of this, a full storage, "Forgot PIN?" and 100 starts in a row. On a Fairphone 6: the update from 1.0.26 with a PIN. Not tried: a real Jellyfin server, a real finger, and turning the phone itself.

## v1.0.26 (2026-12-27)

Opening a photo from a large folder could use up the phone's memory and end the app: it opened every photo of the folder at full size. Now only the photo you look at and the ones beside it are opened. (Tried with a made-up folder of 300 photos on a Fairphone 6 and on a PC with the phone's system.)
- **Fixed:** Double tap on a photo zooms to where you tapped, not to the middle, and no longer hides the bars.
- **New:** A photo that can't be opened says so; before, the screen stayed black.
- **Better:** Recordings and the tracks of a playlist load their pictures as you scroll.
- **Fixed:** Saving a user's rights, your audio and subtitle settings, server settings or the details of a film or show changes only what you changed. It wrote everything back as it was when the page opened, so a change made elsewhere in the meantime was lost, and if the server's answer was incomplete, all rights of that user could be emptied. In that case nothing is saved now and the app says so.
- **Fixed:** A genre or studio with a comma in its name is no longer split in two when you change something else.
- **Fixed:** With very large text the page of a user was wider than the screen, so its switches were out of view.

## v1.0.25 (2026-12-27)

Leaving Settings while JellyCtrl asked for your finger could still turn fingerprint unlock on. The question now ends when you leave the page. (Seen on a Fairphone 6 with a stand-in fingerprint reader; not tried with a real finger.)

- When the first photo of a folder couldn't be shown, a tap on another one could open the first, going by the code. The one you tap opens now.
- Turned sideways with very large text, the pages with posters grew without end and the window could stay empty.
- After deleting a download the list jumped to the top, so the next tap could be for another film. It stays where it is now.
- While something was downloading, a press on a button in that list was often lost.
- A screen reader says what the account button is, not only its letter.
- Long titles of libraries fit beside the buttons.

## v1.0.24 (2026-12-27)

**Better:** - When Jellyfin refuses your sign-in, the app no longer sends the same sign-in again and again by itself. The page says so, and it is sent again after "Retry", a new sign-in or when you open the app again. A page of a Wi-Fi network or a proxy in between doesn't count as a refusal: then it just goes on trying.
- Films you watch without a connection: when you watched further on another device meanwhile, that newer place stays. A song you heard to its end counts as heard, also when you play it again later. A film paused here doesn't replace what you watched elsewhere after that.
- "Repeat one" ends when you start another album, playlist or song. For another song from the same list it stays on.
- A setting that can't be saved, for example because the storage is full, is said instead of being lost without a word.
- Pages and buttons no longer run off the screen with very large text in German and French, and longer descriptions aren't cut off after a few lines.
- The dots of a long PIN stay on the screen.
- A screen reader reads the delete key of the PIN pad by its name.
- The corners of a long message no longer cut into its words.
- Files you save are written whole: when that fails, the file from before stays. (Found by reading the code.)

Security: stricter checks when you change the PIN, turn on the fingerprint or turn off the app lock. The PIN page opened from Settings has a back button. What other apps ask JellyCtrl to open waits until it is unlocked.

Tried on a Fairphone 6 with a made-up server and a stand-in fingerprint reader, with the update from 1.0.23; the PIN, the sign-in and the settings stay. Films without a connection, an item the server can't answer for, music, Dutch, and the names for a screen reader on a PC with the phone's system. Not tried with a real server or a real finger.

## v1.0.23 (2026-12-26)

Films with a separate subtitle file: if the server took long to send the file, the picture stayed black until it came, with every subtitle format (seen in 1.0.22). JellyCtrl waits 8 seconds at most now. A file that is missing, late or damaged no longer holds the film up: it plays without subtitles, and JellyCtrl says so. Choose them again to try once more.

After jumping in a film, the lines of a separate subtitle file could come late by the whole jump, until the next jump (seen in 1.0.22 on a test film whose lines show their own time). They stay in step now.

Subtitles in the .ass and .ssa formats show their lines; JellyCtrl reads them itself, as text without their own fonts and colours.

If the phone's hardware decoder hangs during a film, that film goes on in software. If it hangs a second time, everything plays in software until you close the player. Tried with a made-up hang.

## v1.0.22 (2026-12-26)

In a film that has subtitles of its own, a chosen subtitle file (.srt) showed the wrong lines or came late, and starting further in with one could make the film hang. On a phone, every line now matched the time in the film: files and the film's own subtitles chosen in turn, off and on again, after jumps, and with a long file from a slow server. Nine starts further in, one after another, went without a hang. Choosing a file while the film is paused shows its line once it plays on.

Films and downloads now go on at the newest place known on this phone. Before, a download played without the server started at the beginning; on a phone it now went on where it was left. (Its title was missing then too, found by reading the code.)

The server is told in the right order when a film starts, how far it is and when it stops, one report after the other. An older place can't take the place of a newer one from this phone any more. (Found by reading the code.) Music uses the same order now: on a phone every song was reported as stopped before the next one started, also when skipping quickly with a slow server.

Closing the app during a film or a song now tells the server where you stopped: the window goes at once, and the app itself ends when the server has answered, after 20 seconds at most. If the server doesn't answer, the place of a download is kept and sent the next time you open the app. With the app lock on, that now happens right after unlocking instead of up to two minutes later.

After signing out, a place of that account can no longer be kept on the phone by a report that was still under way. (Found by reading the code.)

The playback speed stays when you choose a subtitle file, and when the app has to start a film again because it hangs.

Changing a track while a film plays, pausing at once and then jumping could make the film hang; on a phone it works now.

Not solved yet: subtitle files in the .ass and .ssa formats probably show no lines (going by the code; not tried on a phone). Subtitles inside the film are not affected by this. Not tried: a subtitle file next to the subtitles of an HLS stream.

## v1.0.21 (2026-12-26)

Subtitles from a file of their own (.srt) ran late after starting a film further in: each line came as many seconds late as the film had been started in. Seen on a phone with 1.0.20; in films without subtitles of their own they are on time now. Subtitle files in the .ass format were not tried.

**Known (corrected after the release):** in a film that has subtitles of its own, a chosen subtitle file can show the wrong lines, or show them late, and starting further in with such a file can make the film hang. This will be fixed in the next version.

Choosing another audio track while a film was paused and then jumping made the film hang for about 12 seconds, until it was started again. Seen on a phone with 1.0.20; now the track changes as soon as the film plays on, and jumping works in between.

After dragging the bar in a film, the bar stood still at the new place while the film went on from somewhere else. Seen on a phone with 1.0.20 at every try; with this version the film goes on from where the bar was let go.

Choosing a subtitle file while a film was paused left the picture black until it played again. Seen on a phone with 1.0.20; now the picture is there.

With a proxy set on the phone (http_proxy), films didn't play ("This won't play right now"): the app hands them to the player from an address of its own on the phone, and that was sent to the proxy too. Seen with 1.0.20 with a proxy that didn't answer; this version played films and music with the same setting. Only the app's own address goes past the proxy, everything else still uses it.

Several jumps in a film or a song shortly after each other now wait for one another, so the player gets one at a time.

The server is told where you are once for a jump, for pause and play, and every ten seconds. Before, one jump sent about a dozen reports within a second. Going by the code, starting further in could also report the beginning for a moment; the place is now kept until the film is there.

## v1.0.20 (2026-12-25)

**New:** after a damaged download list, files could stay behind in the downloads folder without the app showing them. Downloads now lists how many there are and how much space they take, and removes them only when you say so. Haptic feedback in the same places as the Android version; it follows the phone's own feedback setting.

**Fixed:** the app no longer waits for a sound service that doesn't answer. A sign-in is never saved unencrypted when the key in the keyring can't be used; it is saved again later. Changing the playback speed no longer jumps back a little. The keys of the PIN page no longer move when a message appears.

Tested on a Fairphone 6 with a stand-in server and made-up media: removing leftover files (the downloads in the list stayed and played), a damaged settings file, and updating from 1.0.19 with a PIN set. Not tested: a real Jellyfin server, a sound service that hangs, the speed change. The haptics were checked without anyone feeling them on the phone.

## v1.0.19 (2026-12-25)

**Fixed:** When a file of JellyCtrl can't be read (accounts, downloads, settings, the app lock's own file), a copy of it is kept first, JellyCtrl goes on with what could be read and says so once, and the app lock stays on. Signing out now only counts when it is really saved on the phone: if that isn't possible, JellyCtrl says that you are still signed in, and the account stays. When you sign out of the last account, the kept copies of a damaged account list go too. When the server sends a change on to another address, JellyCtrl no longer takes that for done: it says that the change wasn't carried out and to check the server address. Seen on a Fairphone 6 with made-up accounts and a test server: the update with an app PIN set, damaged files with the message about them, signing out refused while nothing could be saved, and signing out of the last account with a kept copy there. The changes sent on to another address, and a damaged account list together with a kept playback position, were only tried in automatic tests. Fingerprint unlock and a real Jellyfin server were not tried.

## v1.0.18 (2026-12-24)

the Sign in, Continue, Save and Approve buttons no longer show a stray picture in front of their text.
Fixed: Source code and Report a bug under You lead to this app's own repository.
Fixed: the second lines under films, shows and albums are no longer bold.
Fixed: the portraits under Cast and crew line up when a name takes two lines.

## v1.0.17 (2026-12-24)

when this phone's keyring is slow or doesn't answer, JellyCtrl says so, waits for it and goes on by itself, instead of asking you to sign in again. Your downloads and the positions you still have to send stay.
Fixed: the brightness you set by swiping in the player is put back at the next start if JellyCtrl was killed or crashed.
Fixed: a PIN that couldn't be checked no longer counts as a wrong one, and the app says so.
Fixed: turning the app lock off only happens when every sign-in can be read without it.
Fixed: the wait after wrong PINs goes on while the app is closed, and doesn't start again.

## v1.0.16 (2026-12-24)

**New:** swipe up or down on the left half of the player for the screen's brightness; your phone's own brightness comes back when you leave the player. Pull down to refresh now also works on a short or empty home screen.

## v1.0.15 (2026-12-23)

"Forgot PIN?" now erases everything JellyCtrl keeps on this phone (accounts, downloads, cached pictures, playback log, settings) and says exactly what goes, as on Android; cut off halfway, it finishes at the next start.

## v1.0.14 (2026-12-23)

The fingerprint text says what really checks it on a Linux phone.

## v1.0.13 (2026-12-23)

"Forgot PIN?" erases the accounts, downloads and pictures before the lock comes off, and finishes at the next start if it was interrupted. Long lists only load the posters near the visible part. Series pages fit the screen at large text, library kinds are in your language, and a title shows when its logo can't be loaded.

## v1.0.12 (2026-12-22)

Tapping the tab you are on scrolls back to the top; messages at the bottom wrap instead of being cut off. A download that was already complete on the phone but not yet finished off no longer fails for good: it starts over.

## v1.0.11 (2026-12-17)

Films in some picture sizes (640x480, 854x480, 1920x800 and others) no longer freeze for seconds when you resume or jump to another spot. Messages appear above the tab bar. The app lock is harder to get around: it stays on when its settings file is removed, locks with the phone's screen, and Forgot PIN asks for the phone's password first.

## v1.0.10 (2026-12-16)

Final review on a real phone: layout and text fixes (labels no longer cut off, in all four languages), lower idle CPU use where found, and screenshots for GNOME Software. Details in the commits.

## v1.0.9 (2026-12-15)

The floating tab bar sits lower: 12 px above the bottom edge instead of higher up, with lists, mini player, buttons and toasts moved along.

## v1.0.8 (2026-12-15)

Full review: memory leaks fixed, lower idle battery use, smoother scrolling with the Android blur, text grows with the system text size, no keyboard popping up on page open, a "Run in the background" switch where the app can run in the background, translations and dates in your language, and many smaller look and stability fixes.

## v1.0.7 (2026-12-14)

Screens line up with the Android app: content and top bars 20 px from both edges, no doubled top bar padding.

## v1.0.6 (2026-12-14)

High-bitrate films no longer stall and fall back to transcoding: a 30 s network buffer instead of 2 s, dead connections are reconnected at once, and a race that could leave playback paused is fixed. Hardware video decoding is back (about half the CPU and cooler), with an automatic restart in software if it ever gets stuck; transcoding is now the last resort. A privacy-safe playback log (~/.local/state/jellyctrl/playback.log) helps diagnose any future problem.

## v1.0.5 (2026-12-14)

The Ctrl Tonal look of the Android app 0.17: colours from one tone (colour from the system accent by default), floating tab bar, new top bars, Continue hero, cards and switches, new app icon, system fonts. Playback is unchanged from 1.0.4.

## v1.0.4 (2026-12-14)

Resuming or seeking a video no longer loads forever: the phone's hardware video decoders hang on seeks, so video is now decoded in software (smooth up to 4K HEVC 10-bit). A watchdog switches to a transcoded stream if playback ever stops making progress, and shows an error with Try again instead of endless loading.

## v1.0.3 (2026-12-14)

Playing a video that starts at a saved position (resume) no longer freezes the app; closing the player and quitting the app now always work, also right after a video; a second player can open while one is closing; long device addresses wrap.

## v1.0.2 (2026-12-13)

The app could make two encryption keys at once and lose data sealed with the first; background checks could hang the first time they needed the keyring.

## v1.0.1 (2026-12-13)

Background checks could hang the first time they needed the keyring.

## v1.0.0 (2026-12-13)

First release.
