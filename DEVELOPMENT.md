# Developing JellyCtrl for Linux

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
(`CTRL_BLUR=0` turns the tab bar's blur off, `CTRL_BLUR_RADIUS=<dp>` sets its radius).

**Playback diagnostics** (Settings › Player › Save playback diagnostics, off by default): when a video stutters or gets stuck, `~/.local/state/jellyctrl/playback.log`
(the one before it in `playback.log.1`, 256 KB each) tells why. It holds only technical facts:
how the video plays (direct or converted), codecs, picture size and bit rates, the decoders GStreamer
picked, pictures shown and dropped, the network buffer and speed, CPU use and temperature every
10 s, seeks, buffering and what the watchdog did; never addresses, sign-ins, titles or other
personal data. Attach it when you report a playback problem.


## Test builds

Every test and measuring hook above (`*_TEST`, `*_TAB`, `*_PAGE`, `*_TEST_FRAMES`, `CTRL_BLUR*`, sign-in
and sample hooks) exists only in builds with the `testhooks` cargo feature, which is off by default and
never used by `scripts/make-release.sh` or `scripts/install-phone.sh`:
`scripts/build-phone.sh --features testhooks`. Logging is quiet by default (warnings and errors only);
`RUST_LOG=jellyctrl=debug` shows more.

### Long runs and large text (test builds)

`JELLYCTRL_TEST_SOAK=5` goes back to the first screen and opens the next tab or screen every 5 s, round and round
(`JELLYCTRL_TEST_SOAK_ONLY=a,b` only those steps; `blank` is a plain page to compare with), to watch memory,
threads and file descriptors over 10 minutes. `JELLYCTRL_TEST_FONT=1.25` or `CTRL_FONT_SCALE=1.25` scales text
like the system's text size and prints `TEST overflow` lines for anything wider than the window.
`CTRL_TEST_RELEASE=1` reports whether closed screens are freed (release.rs; `=0` keeps their handlers).
`CTRL_BLUR_TRACK=0` makes a bar blur again on every change (blurbar.rs v5 trackers off).
Run these in a private headless phoc (WLR_BACKENDS=headless, temp HOME/XDG, private D-Bus, throwaway keyring).

## Releases

Releases are built by GitHub Actions, not on the PC (`.github/workflows/ci.yml`): bump `version` in
`Cargo.toml`, write the release note as the commit message's body, push to main. The tests run first;
then `scripts/make-release.sh` builds the tarball natively on aarch64 in Alpine edge, and the release is
published with the tarball, its SHA-256 and a build attestation.
