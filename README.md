# JellyCtrl for Linux phones

[![Tests](https://github.com/VoidedKN0X/JellyCtrl-Linux/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/VoidedKN0X/JellyCtrl-Linux/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/VoidedKN0X/JellyCtrl-Linux?label=release)](https://github.com/VoidedKN0X/JellyCtrl-Linux/releases/latest) [![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

A native GTK4/libadwaita version of [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl), the app
for your [Jellyfin](https://jellyfin.org) server, for Linux phones (postmarketOS/Alpine, Phosh).
Watch movies and shows, listen to music, watch Live TV and manage your server. Written in Rust
against Jellyfin's REST API, with the Android app's "Ctrl Tonal" look, and GStreamer as the
player. No Android runtime, no emulation, no web view.

Part of the Ctrl series by VKNXWorks.

## Screenshots

<p>
  <img src="data/screenshots/1-home.png" width="200" alt="Home: continue watching and what&#x27;s new">
  <img src="data/screenshots/2-search.png" width="200" alt="Search across films, shows and music">
  <img src="data/screenshots/3-you.png" width="200" alt="Favourites, downloads, casting and watching together">
  <img src="data/screenshots/4-player.png" width="200" alt="The player with chapters and Skip intro">
</p>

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
crop or stretch, quality, swipe gestures (brightness on the left, volume on the right, seeking, double-tap to skip), progress synced
with your server, and **search and download subtitles** with your server's subtitle plugins
(such as OpenSubtitles), from the player or the title page.

**Music** with background playback (also with the window closed), queue (play next, add, reorder,
remove), shuffle, repeat, gapless playback, instant mix and synced lyrics; a mini player and a Now
playing screen, and media controls on Phosh's lock screen, in its quick settings and on Bluetooth
devices (MPRIS).

**Browse and search**: libraries with their own views (movies, shows, music albums, artists, songs
and genres, music videos, collections, playlists, books, photos, folders), sorting, filters,
genres, studios, people, favourites, photo libraries with zoom (no JPEG XL pictures or SVG drawings), and title pages for every kind of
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
chosen time, and "Forgot PIN?", which asks for the phone's own password and erases everything
JellyCtrl keeps here, the lock last; while locked your sign-ins stay encrypted with the PIN, and music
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

**Short vibrations** when you switch tabs, flip a switch or type your PIN; a firmer one when you hold an item and after a
wrong PIN. They follow the phone's own feedback setting (feedbackd): on silent nothing vibrates. The app has no switch of
its own for them.

Not possible on Phosh: hiding the app in screenshots and in the app switcher (no such feature
exists for apps there), picture-in-picture, choosing between Android's Media3 and mpv players (there's one GStreamer
player here, with the server converting what it can't play) and its hardware-decoding switch (the
hardware decoder is used whenever it works, software decoding when it doesn't; the setting is kept
for backups), and audio passthrough (the phone has no HDMI or S/PDIF output; the setting is kept for backups).
Download progress shows as a notification text that updates, as Phosh has no progress
notifications. "Colour from wallpaper" uses the accent colour you pick in Phosh's settings, as
Phosh has no colours taken from the wallpaper itself.

## Install on your phone (postmarketOS / Alpine, aarch64)

**With apk (recommended).** Add the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk) to the phone once (three commands, in its README), then:

```sh
sudo apk add jellyctrl
```

It installs in `/usr` with everything it needs, and updates with the rest of the system (`sudo apk upgrade`, or GNOME Software's updates).

**Or by hand, from a release:**

Download `JellyCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the
[latest release](https://github.com/VoidedKN0X/JellyCtrl-Linux/releases/latest), then on the phone:

```sh
sudo apk add gtk4.0 libadwaita gnome-keyring gst-plugins-good gst-plugins-bad gst-libav gst-plugins-rs-gtk4
tar xzf JellyCtrl-Linux-*-aarch64-alpine.tar.gz && cd JellyCtrl-Linux-*-aarch64-alpine
sh install.sh
```

JellyCtrl installs into your own `~/.local` (no root needed). Your sign-ins are encrypted
with a key in the keyring (gnome-keyring), so it needs to be running, as it is on Phosh.

## Built by GitHub

**Built by GitHub, not on a personal computer.** Releases are built by [GitHub Actions](.github/workflows/ci.yml)
from the code in this repository, natively on aarch64 in Alpine edge, after the tests pass; the job that
builds has no secrets and the job that publishes runs none of the app's code.

**Check a download.** Compare `sha256sum JellyCtrl-Linux-<version>-aarch64-alpine.tar.gz` with the SHA-256 in
the release notes, and check where it was built with the [GitHub CLI](https://cli.github.com/):
`gh attestation verify JellyCtrl-Linux-<version>-aarch64-alpine.tar.gz -R VoidedKN0X/JellyCtrl-Linux --signer-workflow VoidedKN0X/ctrl-apk/.github/workflows/app-release.yml`
(the release workflow is shared by all Ctrl apps and lives in the Ctrl apk repository).

## Privacy

JellyCtrl talks only to your own Jellyfin servers; to find them it sends a short broadcast on your own network. Sign-ins are kept encrypted, with a key in the phone's keyring. It has no analytics and writes no log files unless you turn on **Save playback diagnostics** in Settings (technical playback facts only, kept on the phone).
Developers: see [DEVELOPMENT.md](DEVELOPMENT.md).

## Security

Found a security problem? Please don't open a public issue: [report it privately](https://github.com/VoidedKN0X/JellyCtrl-Linux/security/advisories/new). [SECURITY.md](SECURITY.md) says what counts, which versions get fixes and how releases are built and protected.

## Support the project

JellyCtrl is free and open source. If it's useful to you, you can support development on [GitHub Sponsors](https://github.com/sponsors/VoidedKN0X). Bugs and ideas are welcome in the [issue tracker](https://github.com/VoidedKN0X/JellyCtrl-Linux/issues). Starring the repo helps too.

## The Ctrl series

Native apps for self-hosted services and everyday tools, all with the same design. Most of them exist for Android and for Linux phones (postmarketOS / Phosh). The Android apps install from their Releases page or the [CtrlF-Droid](https://github.com/VoidedKN0X/CtrlF-Droid) F-Droid repo, the Linux apps with apk from the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk).

| App | What it's for | Android | Linux |
| --- | --- | --- | --- |
| AdCtrl | Control your AdGuard Home DNS server | [AdCtrl](https://github.com/VoidedKN0X/AdCtrl) | [AdCtrl-Linux](https://github.com/VoidedKN0X/AdCtrl-Linux) |
| ArrCtrl | Radarr, Sonarr, Prowlarr, Bazarr, qBittorrent, autobrr and Cleanuparr in one app | [ArrCtrl](https://github.com/VoidedKN0X/ArrCtrl) | [ArrCtrl-Linux](https://github.com/VoidedKN0X/ArrCtrl-Linux) |
| AskCtrl | Chat with Claude, OpenAI and your own AI servers, with your own keys | [AskCtrl](https://github.com/VoidedKN0X/AskCtrl) | [AskCtrl-Linux](https://github.com/VoidedKN0X/AskCtrl-Linux) |
| AuthCtrl | Offline two-factor authenticator with an encrypted vault | [AuthCtrl](https://github.com/VoidedKN0X/AuthCtrl) | [AuthCtrl-Linux](https://github.com/VoidedKN0X/AuthCtrl-Linux) |
| BeamCtrl | TV remote for phones with an IR blaster | [BeamCtrl](https://github.com/VoidedKN0X/BeamCtrl) | – |
| BinCtrl | Waste collection calendar for Belgium, with reminders | [BinCtrl](https://github.com/VoidedKN0X/BinCtrl) | [BinCtrl-Linux](https://github.com/VoidedKN0X/BinCtrl-Linux) |
| CallCtrl | Phone app: dialer, call history and in-call screen | [CallCtrl](https://github.com/VoidedKN0X/CallCtrl) | – |
| CameraCtrl | Private camera with RAW (DNG) on every lens | [CameraCtrl](https://github.com/VoidedKN0X/CameraCtrl) | [CameraCtrl-Linux](https://github.com/VoidedKN0X/CameraCtrl-Linux) |
| ChatCtrl | Matrix chat client for matrix.org and self-hosted Synapse | [ChatCtrl](https://github.com/VoidedKN0X/ChatCtrl) | [ChatCtrl-Linux](https://github.com/VoidedKN0X/ChatCtrl-Linux) |
| ClockCtrl | Alarms, timers, stopwatch and world clock | [ClockCtrl](https://github.com/VoidedKN0X/ClockCtrl) | [ClockCtrl-Linux](https://github.com/VoidedKN0X/ClockCtrl-Linux) |
| ContactCtrl | Contacts: browse, edit, import and export | [ContactCtrl](https://github.com/VoidedKN0X/ContactCtrl) | – |
| CordCtrl | Unofficial, native Discord client | [CordCtrl](https://github.com/VoidedKN0X/CordCtrl) | [CordCtrl-Linux](https://github.com/VoidedKN0X/CordCtrl-Linux) |
| CraftyCtrl | Manage Minecraft servers on Crafty Controller | [CraftyCtrl](https://github.com/VoidedKN0X/CraftyCtrl) | [CraftyCtrl-Linux](https://github.com/VoidedKN0X/CraftyCtrl-Linux) |
| DateCtrl | Calendar for the calendars on your phone and your accounts | [DateCtrl](https://github.com/VoidedKN0X/DateCtrl) | [DateCtrl-Linux](https://github.com/VoidedKN0X/DateCtrl-Linux) |
| DiagCtrl | Offline phone tests and reports | [DiagCtrl](https://github.com/VoidedKN0X/DiagCtrl) | – |
| DocCtrl | Private, offline viewer for PDFs, e-books and comics | [DocCtrl](https://github.com/VoidedKN0X/DocCtrl) | [DocCtrl-Linux](https://github.com/VoidedKN0X/DocCtrl-Linux) |
| FilesCtrl | File manager with NFS, SMB, SFTP, FTP and WebDAV | [FilesCtrl](https://github.com/VoidedKN0X/FilesCtrl) | [FilesCtrl-Linux](https://github.com/VoidedKN0X/FilesCtrl-Linux) |
| FluxCtrl | Native Fluxer chat client with voice and video calls | [FluxCtrl](https://github.com/VoidedKN0X/FluxCtrl) | [FluxCtrl-Linux](https://github.com/VoidedKN0X/FluxCtrl-Linux) |
| FrigateCtrl | Watch and review your Frigate NVR cameras | [FrigateCtrl](https://github.com/VoidedKN0X/FrigateCtrl) | [FrigateCtrl-Linux](https://github.com/VoidedKN0X/FrigateCtrl-Linux) |
| GalleryCtrl | Private, offline gallery with an encrypted vault | [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) | [GalleryCtrl-Linux](https://github.com/VoidedKN0X/GalleryCtrl-Linux) |
| HomeCtrl | Native app for your Home Assistant | [HomeCtrl](https://github.com/VoidedKN0X/HomeCtrl) | [HomeCtrl-Linux](https://github.com/VoidedKN0X/HomeCtrl-Linux) |
| ImmichCtrl | Photos and backup for your Immich server | [ImmichCtrl](https://github.com/VoidedKN0X/ImmichCtrl) | [ImmichCtrl-Linux](https://github.com/VoidedKN0X/ImmichCtrl-Linux) |
| **JellyCtrl** (this app) | Movies, shows, music and Live TV from Jellyfin | [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl) | [JellyCtrl-Linux](https://github.com/VoidedKN0X/JellyCtrl-Linux) |
| LijnCtrl | Live De Lijn bus and tram departures | [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl) | [LijnCtrl-Linux](https://github.com/VoidedKN0X/LijnCtrl-Linux) |
| LinkCtrl | Connect your phone and computer (KDE Connect) | [LinkCtrl](https://github.com/VoidedKN0X/LinkCtrl) | [LinkCtrl-Linux](https://github.com/VoidedKN0X/LinkCtrl-Linux) |
| LumenCtrl | Private, offline photo and video editor | [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl) | [LumenCtrl-Linux](https://github.com/VoidedKN0X/LumenCtrl-Linux) |
| MailCtrl | Email for Gmail and Proton Mail | [MailCtrl](https://github.com/VoidedKN0X/MailCtrl) | [MailCtrl-Linux](https://github.com/VoidedKN0X/MailCtrl-Linux) |
| MapsCtrl | Private, offline maps and navigation | [MapsCtrl](https://github.com/VoidedKN0X/MapsCtrl) | [MapsCtrl-Linux](https://github.com/VoidedKN0X/MapsCtrl-Linux) |
| MemoCtrl | Notes on your Memos server | [MemoCtrl](https://github.com/VoidedKN0X/MemoCtrl) | [MemoCtrl-Linux](https://github.com/VoidedKN0X/MemoCtrl-Linux) |
| NaviCtrl | Music player for Navidrome servers | [NaviCtrl](https://github.com/VoidedKN0X/NaviCtrl) | [NaviCtrl-Linux](https://github.com/VoidedKN0X/NaviCtrl-Linux) |
| NtfyCtrl | Shared ntfy push service for the Ctrl apps, with topics and history | – | [NtfyCtrl-Linux](https://github.com/VoidedKN0X/NtfyCtrl-Linux) |
| PaperCtrl | Scan and browse documents on Paperless-ngx | [PaperCtrl](https://github.com/VoidedKN0X/PaperCtrl) | [PaperCtrl-Linux](https://github.com/VoidedKN0X/PaperCtrl-Linux) |
| PrintCtrl | Bambu Lab printers through Bambuddy, and Spoolman spools | [PrintCtrl](https://github.com/VoidedKN0X/PrintCtrl) | [PrintCtrl-Linux](https://github.com/VoidedKN0X/PrintCtrl-Linux) |
| ProxCtrl | Manage your Proxmox VE server | [ProxCtrl](https://github.com/VoidedKN0X/ProxCtrl) | [ProxCtrl-Linux](https://github.com/VoidedKN0X/ProxCtrl-Linux) |
| RecorderCtrl | Private, offline voice recorder | [RecorderCtrl](https://github.com/VoidedKN0X/RecorderCtrl) | [RecorderCtrl-Linux](https://github.com/VoidedKN0X/RecorderCtrl-Linux) |
| ReelCtrl | Video and music player for the files on your phone and network streams | [ReelCtrl](https://github.com/VoidedKN0X/ReelCtrl) | [ReelCtrl-Linux](https://github.com/VoidedKN0X/ReelCtrl-Linux) |
| RideCtrl | Offline maintenance, fuel and mod log for your vehicles | [RideCtrl](https://github.com/VoidedKN0X/RideCtrl) | [RideCtrl-Linux](https://github.com/VoidedKN0X/RideCtrl-Linux) |
| SeerrCtrl | Request movies and shows on Seerr / Jellyseerr | [SeerrCtrl](https://github.com/VoidedKN0X/SeerrCtrl) | [SeerrCtrl-Linux](https://github.com/VoidedKN0X/SeerrCtrl-Linux) |
| SendCtrl | Send files and text to nearby devices with LocalSend | [SendCtrl](https://github.com/VoidedKN0X/SendCtrl) | [SendCtrl-Linux](https://github.com/VoidedKN0X/SendCtrl-Linux) |
| ShutterCtrl | Remote control and photo transfer for Canon cameras | [ShutterCtrl](https://github.com/VoidedKN0X/ShutterCtrl) | – |
| SkyCtrl | Weather, air quality, pollen and warnings for your places | [SkyCtrl](https://github.com/VoidedKN0X/SkyCtrl) | [SkyCtrl-Linux](https://github.com/VoidedKN0X/SkyCtrl-Linux) |
| SoundCtrl | JBL headphones and speakers, without the account | [SoundCtrl](https://github.com/VoidedKN0X/SoundCtrl) | – |
| SumCtrl | Offline calculator, unit converter and work tools | [SumCtrl](https://github.com/VoidedKN0X/SumCtrl) | [SumCtrl-Linux](https://github.com/VoidedKN0X/SumCtrl-Linux) |
| SynapseCtrl | Administer your Matrix Synapse server | [SynapseCtrl](https://github.com/VoidedKN0X/SynapseCtrl) | [SynapseCtrl-Linux](https://github.com/VoidedKN0X/SynapseCtrl-Linux) |
| TalkCtrl | Cardo intercom settings, radio and updates | [TalkCtrl](https://github.com/VoidedKN0X/TalkCtrl) | – |
| TapoCtrl | Tapo plugs, bulbs and cameras on your home network | [TapoCtrl](https://github.com/VoidedKN0X/TapoCtrl) | [TapoCtrl-Linux](https://github.com/VoidedKN0X/TapoCtrl-Linux) |
| TextCtrl | Private SMS and MMS messaging | [TextCtrl](https://github.com/VoidedKN0X/TextCtrl) | – |
| TrueCtrl | Monitor and manage your TrueNAS server | [TrueCtrl](https://github.com/VoidedKN0X/TrueCtrl) | [TrueCtrl-Linux](https://github.com/VoidedKN0X/TrueCtrl-Linux) |
| TubeCtrl | YouTube without ads, with SponsorBlock, Return YouTube Dislike and DeArrow | [TubeCtrl](https://github.com/VoidedKN0X/TubeCtrl) | [TubeCtrl-Linux](https://github.com/VoidedKN0X/TubeCtrl-Linux) |
| VaultCtrl | Bitwarden and Vaultwarden password manager | [VaultCtrl](https://github.com/VoidedKN0X/VaultCtrl) | [VaultCtrl-Linux](https://github.com/VoidedKN0X/VaultCtrl-Linux) |
| WakeCtrl | Keep the screen awake, per app or while charging | [WakeCtrl](https://github.com/VoidedKN0X/WakeCtrl) | – |
| WrtCtrl | Manage your OpenWrt router | [WrtCtrl](https://github.com/VoidedKN0X/WrtCtrl) | [WrtCtrl-Linux](https://github.com/VoidedKN0X/WrtCtrl-Linux) |

## License

GPL-3.0-only, like JellyCtrl. © VKNXWorks. JellyCtrl is an independent app and isn't made by or
affiliated with the Jellyfin project.
