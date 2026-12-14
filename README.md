# JellyCtrl for Linux phones

A native GTK4/libadwaita version of [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl), the app
for your [Jellyfin](https://jellyfin.org) server, for Linux phones (postmarketOS/Alpine, Phosh).
Watch movies and shows, listen to music, watch Live TV and manage your server. Written in Rust
against Jellyfin's REST API, with the Android app's "Ctrl Tonal" look, and GStreamer as the
player. No Android runtime, no emulation, no web view.

Part of the Ctrl series by VKNXWorks.

## Install on your phone (postmarketOS / Alpine, aarch64)

Download `JellyCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the
[latest release](https://github.com/VoidedKN0X/JellyCtrl-Linux/releases/latest), then on the phone:

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring gst-plugins-good gst-plugins-bad gst-libav
tar xzf JellyCtrl-Linux-*-aarch64-alpine.tar.gz && cd JellyCtrl-Linux-*-aarch64-alpine
sh install.sh
```

JellyCtrl installs into your own `~/.local` (no root needed). Your sign-ins are kept in the
keyring (gnome-keyring), so it needs to be running, as it is on Phosh.

## Features

Everything JellyCtrl for Android does, on a Linux phone:

**Plays almost anything directly**: one GStreamer engine plays the original file whenever it can;
when it can't, your server converts it, at the quality you choose, with a separate limit for mobile
data. Video is decoded by the phone's hardware decoder (software decoding takes over for a video
the hardware gets stuck on), with a 30-second network buffer that rides out Wi-Fi hiccups and
reconnects by itself when a connection dies. Playback never hangs on an endless spinner: when a
video stops moving on, it starts again where it was; if it gets stuck again (or the phone can't
decode it in time), the server converts it, and if that doesn't help either you get the reason
and "Try again".

**Home** with the Continue card, the featured carousel of new films and shows, Continue watching,
Next up, upcoming episodes, On TV now, Keep listening and "New in …" for every library; you choose
which rows show and their order. Pull down to refresh.

**Video player**: skip intro, recap, preview and credits (ask, automatic or off), next-episode
autoplay with a countdown, scrubbing previews (trickplay), chapters (previous, next and a list), a
sleep timer, audio and subtitle tracks, subtitle size, colour and timing, playback speed, fit,
crop or stretch, quality, swipe gestures (volume, seeking, double-tap to skip), progress synced
with your server, and **search and download subtitles** with your server's subtitle plugins
(such as OpenSubtitles), from the player or the title page.

**Music** with background playback (also with the window closed), queue (play next, add, reorder,
remove), shuffle, repeat, gapless playback, instant mix and synced lyrics; a mini player and a Now
playing screen, and media controls on Phosh's lock screen, in its quick settings and on Bluetooth
devices (MPRIS).

**Browse and search**: libraries with their own views (movies, shows, music albums, artists, songs
and genres, music videos, collections, playlists, books, photos, folders), sorting, filters,
genres, studios, people, favourites, photo libraries with zoom, and title pages for every kind of
item: versions, audio and subtitles to play with, seasons and episodes, tracks, cast and crew,
extras, trailers, chapters, similar titles, links, watched and favourite, add to a playlist,
refresh, edit the details and delete (admins). Long-press any card for its menu.

**Live TV** with channels, a guide, recordings and scheduled recordings.

**Downloads** for watching offline: movies, episodes (one, a whole season or series, or the next
few unwatched), music and albums; the original file or a smaller version converted by your server
at the bitrate you pick; subtitles saved with them; a space limit, Wi-Fi only, resume after a
dropped connection, they carry on with the window closed and pick up again after a restart, and
what you watch offline is marked on your server once you're back online.

**Remote control** of your other Jellyfin devices, and **be controlled** from another device:
while JellyCtrl is open (or playing music), the Jellyfin web app or another phone on your account
can start, pause and seek playback here (can be switched off). **Watch together** with Jellyfin's
SyncPlay: start or join a group, and play, pause and seeking stay in step for everyone.

**Full server dashboard**: activity and what's playing, users (permissions, library access,
passwords), libraries (add with a folder browser, scan, folders), scheduled tasks, plugins and
the catalogue, logs, the activity log, devices, API keys, server settings and editing an item's
details.

**Privacy and security**: your password is never stored; the sign-in token is encrypted with a
key kept in the keyring, and so are the download list and offline positions. **App lock** with
its own PIN (at least 6 digits, PBKDF2 with 600,000 rounds and a keyring pepper) and optional
fingerprint unlock through fprintd, wrong-PIN waits that survive restarts, lock again after a
chosen time, and "Forgot PIN?"; while locked your sign-ins stay encrypted with the PIN, and music
and downloads that are already running carry on. Credentials never go over plain HTTP unless you
chose that server's http:// address after a clear warning, and never to another site.
Telemetry-free: JellyCtrl only talks to your own server (and, to find servers, a short broadcast
on your own network).

**Everything else**: finds servers on your network, Quick Connect sign-in and approving Quick
Connect codes for other devices, several accounts and servers, change your password, **Open in
ArrCtrl** and **Request in SeerrCtrl** from movie and series pages (when those apps are
installed), `jellyctrl://item?…` links from ArrCtrl's "Play in JellyCtrl", settings backup and
restore in the same file format as the Android app (settings only, never sign-ins or the PIN),
the **Ctrl Tonal look** (every screen built from deep tones of one colour, worked out from your
phone's accent colour with "Colour from wallpaper", on by default, or from JellyCtrl's own teal;
solid rounded cards, a floating pill tab bar that blurs what scrolls under it, and "Reduce transparency" for a solid one), light,
dark and black themes, a tablet layout, and English, Dutch, French and German (following the phone's language).

Not possible on Phosh: hiding the app in screenshots and in the app switcher (no such feature
exists for apps there), picture-in-picture, the brightness swipe gesture (apps can't set the
screen brightness), choosing between Android's Media3 and mpv players (there's one GStreamer
player here, with the server converting what it can't play) and its hardware-decoding switch (the
hardware decoder is used whenever it works, software decoding when it doesn't; the setting is kept
for backups), and audio passthrough (the phone has no HDMI or S/PDIF output; the setting is kept for backups).
Download progress shows as a notification text that updates, as Phosh has no progress
notifications. "Colour from wallpaper" uses the accent colour you pick in Phosh's settings, as
Phosh has no colours taken from the wallpaper itself. "Forgot PIN?" asks for your fingerprint first when one is enrolled, as Phosh
offers apps no way to ask for the phone's own screen lock.

## Build

```sh
scripts/make-sysroot.sh                            # once: the phone's libraries (Alpine aarch64)
scripts/build-phone.sh --release                   # cross-build for the phone
PHONE=user@172.16.42.1 scripts/install-phone.sh    # build and install into the phone's ~/.local
scripts/make-release.sh                            # the release tarball
cargo run                                          # run on this computer for testing
python3 -I scripts/i18n.py table . <JellyCtrl Android>/app/src/main/res   # translation tables
```

For checking screens on a device: `JELLYCTRL_TAB=search`, `JELLYCTRL_PAGE=you` (or `settings`,
`downloads`, `item/<id>`, `play/<id>`, `admin`, `livetv`, `now-playing`, …),
`JELLYCTRL_THEME=light`, `JELLYCTRL_SEARCH=<text>` and
`JELLYCTRL_SIGNIN='<address>|<user>|<password>'` (signs in when there's no account yet).
`JELLYCTRL_TEST=1` runs a separate test instance (its own app ID and keyring items; point
`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_CACHE_HOME` at a temporary folder too); there,
`JELLYCTRL_TEST_SEEKS=8:600000,20:30000` seeks the player (after 8 s to 600000 ms, …).
`JELLYCTRL_HW_DECODE=0` decodes video in software only, and in a test instance
`JELLYCTRL_TEST_DIPS=20,40` fakes a short network buffering dip after 20 and 40 s.
`JELLYCTRL_TEST_FRAMES=12` scrolls the visible tab for 4 s after 12 s and prints the frame times
(`CTRL_BLUR=0` turns the tab bar's blur off, `CTRL_BLUR_RADIUS=20` sets its radius).

**Playback diagnostics**: when a video stutters or gets stuck, `~/.local/state/jellyctrl/playback.log`
(the one before it in `playback.log.1`, 256 KB each) tells why. It holds only technical facts:
how the video plays (direct or converted), codecs, picture size and bit rates, the decoders GStreamer
picked, pictures shown and dropped, the network buffer and speed, CPU use and temperature every
10 s, seeks, buffering and what the watchdog did; never addresses, sign-ins, titles or other
personal data. Attach it when you report a playback problem.

## License

GPL-3.0-only, like JellyCtrl. © VKNXWorks. JellyCtrl is an independent app and isn't made by or
affiliated with the Jellyfin project.
