// SPDX-License-Identifier: GPL-3.0-only
//! Separate .ass/.ssa subtitle files as .srt text: GStreamer's parser for loose subtitle files doesn't
//! know these formats and would show nothing. Styles, positions and drawings are left out, the words
//! and their times stay. Lines that overlap in time are shown together, one below the other: the text
//! overlay shows one entry at a time and would hold the second one back.
//! The same file in every app that needs it (~/ctrl-tools/linux-shared/ass.rs).

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};

/// Larger files aren't read (a whole film's lines are well below 1 MB; fonts can be packed along).
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_LINES: usize = 100_000;
const MAX_OUT: usize = 16 * 1024 * 1024;
/// So many characters of one line at most.
const MAX_WORDS: usize = 2000;
/// So many different lines at once at most.
const AT_ONCE: usize = 8;

/// By its name: is this a file for [`in_memory`]?
pub fn is(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| ["ass", "ssa"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// What's in an .ass/.ssa file as an .srt file that exists in memory only, with the address to play it
/// from. It's gone when the File is dropped. Not for the main thread: a large file takes half a second.
/// None if there's nothing to show.
pub fn in_memory(bytes: &[u8]) -> Option<(File, String)> {
    let srt = to_srt(bytes)?;
    unsafe extern "C" {
        fn memfd_create(name: *const std::ffi::c_char, flags: std::ffi::c_uint) -> std::ffi::c_int;
    }
    // SAFETY: a constant name and MFD_CLOEXEC; the descriptor is checked and belongs to the File alone.
    let mut f = unsafe {
        let fd = memfd_create(c"subtitles".as_ptr(), 1);
        if fd < 0 {
            return None;
        }
        File::from_raw_fd(fd)
    };
    f.write_all(srt.as_bytes()).ok()?;
    let at = format!("file:///proc/self/fd/{}", f.as_raw_fd());
    Some((f, at))
}

/// The file as .srt, or None if it's too large or has no line to show.
pub fn to_srt(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut lines = parse(&decode(bytes));
    lines.sort_by_key(|l| l.start); // keeps the file's order for lines that start together
    write(&lines)
}

struct Line {
    start: u64,
    end: u64,
    text: String,
}

fn decode(b: &[u8]) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>())
    };
    match b {
        [0xff, 0xfe, r @ ..] => wide(r, u16::from_le_bytes),
        [0xfe, 0xff, r @ ..] => wide(r, u16::from_be_bytes),
        _ => {
            let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
            // One damaged or cut-off letter doesn't make a UTF-8 file something else. Without any
            // letter of UTF-8's own it's an older file: Windows-1252.
            let (mut good, mut bad) = (0, 0);
            for c in b.utf8_chunks() {
                good += c.valid().chars().filter(|c| !c.is_ascii()).count();
                bad += usize::from(!c.invalid().is_empty());
            }
            if bad == 0 || good > bad { String::from_utf8_lossy(b).into_owned() } else { b.iter().map(|&c| western(c)).collect() }
        }
    }
}

/// A letter of Windows-1252: Latin-1, with quotes, dashes and the like where that has control codes.
fn western(c: u8) -> char {
    const OWN: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•',
        '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    match c {
        0x80..=0x9f => OWN[usize::from(c - 0x80)],
        _ => c as char,
    }
}

fn parse(s: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut events = false;
    // Where Start and End are, and how many fields there are; Text is always the last one.
    let mut form = (1, 2, 10);
    for l in s.lines().map(str::trim_start) {
        if l.starts_with('[') {
            events = l.trim_end().eq_ignore_ascii_case("[Events]");
            continue;
        }
        let Some((kind, rest)) = l.split_once(':').filter(|_| events) else { continue };
        if kind.eq_ignore_ascii_case("Format") {
            let f: Vec<_> = rest.split(',').map(str::trim).collect();
            let at = |n: &str| f.iter().position(|x| x.eq_ignore_ascii_case(n));
            if let (Some(a), Some(b)) = (at("Start"), at("End")) {
                form = (a, b, f.len());
            }
        } else if kind.eq_ignore_ascii_case("Dialogue") {
            let f: Vec<_> = rest.splitn(form.2, ',').collect();
            if f.len() < form.2 || form.0.max(form.1) >= form.2 - 1 {
                continue;
            }
            let (Some(start), Some(end)) = (time(f[form.0]), time(f[form.1])) else { continue };
            let text = plain(f[form.2 - 1]);
            if end > start && !text.is_empty() {
                out.push(Line { start, end, text });
                if out.len() == MAX_LINES {
                    break;
                }
            }
        }
    }
    out
}

/// "h:mm:ss.cc" in milliseconds. Before the film's start is its start.
fn time(s: &str) -> Option<u64> {
    if s.trim_start().starts_with('-') {
        return Some(0);
    }
    let mut p = s.trim().splitn(3, ':');
    let (h, m, s) = (p.next()?, p.next()?, p.next()?);
    let (s, frac) = s.split_once('.').unwrap_or((s, ""));
    let n = |s: &str| s.parse::<u32>().ok().map(u64::from);
    let ms = if frac.is_empty() { 0 } else { n(&format!("{:0<3}", frac.get(..frac.len().min(3))?))? };
    Some(((n(h)? * 60 + n(m)?) * 60 + n(s)?) * 1000 + ms)
}

/// The words of a line, without the codes in braces and without drawings.
fn plain(s: &str) -> String {
    let (mut out, mut drawing, mut rest) = (String::new(), false, s);
    loop {
        let (words, codes) = rest.split_once('{').map_or((rest, None), |(w, c)| (w, Some(c)));
        if !drawing {
            out.push_str(words);
        }
        let Some(codes) = codes else { break };
        let Some((codes, after)) = codes.split_once('}') else {
            // Never closed: these are words. (Not looked for again at every further brace.)
            if !drawing {
                out.push('{');
                out.push_str(codes);
            }
            break;
        };
        for c in codes.split('\\').skip(1) {
            // \p1 starts a drawing, \p0 ends it; \pos, \pbo and the like are something else.
            if let Some(Ok(n)) = c.trim().strip_prefix('p').map(str::parse::<u32>) {
                drawing = n > 0;
            }
        }
        rest = after;
    }
    let out = out.replace("\\N", "\n").replace("\\n", " ").replace("\\h", "\u{a0}");
    // An empty line would end the entry in an .srt file.
    let out = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    let out: String = out.chars().take(MAX_WORDS).collect();
    // Words in < > are words here, not markup: with something invisible after the < (a word joiner)
    // the .srt side doesn't take them for a tag. It escapes & and < itself.
    out.replace('<', "<\u{2060}")
}

fn write(lines: &[Line]) -> Option<String> {
    let mut marks: Vec<u64> = lines.iter().flat_map(|l| [l.start, l.end]).collect();
    marks.sort_unstable();
    marks.dedup();
    let mut ends: Vec<usize> = (0..lines.len()).collect();
    ends.sort_by_key(|&i| lines[i].end);
    // The same words get the same number: only numbers are compared from moment to moment.
    let mut known = HashMap::new();
    let ids: Vec<usize> = lines.iter().enumerate().map(|(i, l)| *known.entry(l.text.as_str()).or_insert(i)).collect();
    let (mut s, mut e) = (0, 0);
    let mut now = BTreeSet::new();
    let mut entries: Vec<(u64, u64, Vec<usize>)> = Vec::new();
    let mut size = 0;
    for m in marks.windows(2) {
        while e < ends.len() && lines[ends[e]].end <= m[0] {
            now.remove(&ends[e]);
            e += 1;
        }
        while s < lines.len() && lines[s].start <= m[0] {
            now.insert(s);
            s += 1;
        }
        // Signs are often written several times on top of each other: the same words once.
        let mut show: Vec<usize> = Vec::new();
        for id in now.iter().take(AT_ONCE * 8).map(|&i| ids[i]) {
            if show.len() < AT_ONCE && !show.contains(&id) {
                show.push(id);
            }
        }
        if show.is_empty() {
            continue;
        }
        match entries.last_mut() {
            Some(l) if l.1 == m[0] && l.2 == show => l.1 = m[1],
            _ => {
                size += show.iter().map(|&i| lines[i].text.len() + 1).sum::<usize>() + 48;
                if size > MAX_OUT {
                    break;
                }
                entries.push((m[0], m[1], show));
            }
        }
    }
    let at = |t: u64| format!("{:02}:{:02}:{:02},{:03}", t / 3_600_000, t / 60_000 % 60, t / 1000 % 60, t % 1000);
    let mut srt = String::new();
    for (i, (a, b, show)) in entries.iter().enumerate() {
        srt.push_str(&format!("{}\n{} --> {}\n", i + 1, at(*a), at(*b)));
        for &l in show {
            srt.push_str(&lines[l].text);
            srt.push('\n');
        }
        srt.push('\n');
    }
    (!srt.is_empty()).then_some(srt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ass(events: &str) -> String {
        format!("[Script Info]\nTitle: x\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}")
    }
    fn d(a: &str, b: &str, t: &str) -> String {
        format!("Dialogue: 0,{a},{b},Default,,0,0,0,,{t}\n")
    }

    #[test]
    fn a_file_in_memory() {
        let (f, at) = in_memory(ass(&d("0:00:01.00", "0:00:02.00", "a")).as_bytes()).unwrap();
        let path = at.strip_prefix("file://").unwrap();
        for _ in 0..2 {
            assert_eq!(std::fs::read_to_string(path).unwrap(), "1\n00:00:01,000 --> 00:00:02,000\na\n\n");
        }
        drop(f);
        assert!(in_memory(b"").is_none());
        assert!(is("film.en.ASS") && is("a.ssa") && !is("film.srt") && !is("ass"));
    }

    #[test]
    fn words_and_times() {
        let s = ass(&(d("0:00:01.50", "0:00:02.00", "Hi, there, you") + "Comment: 0,0:00:01.00,0:00:09.00,Default,,0,0,0,,no\n" + &d("1:02:03.04", "1:02:04.00", r"{\i1}one{\i0}\Ntwo\hx{\pos(1,2)}")));
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:01,500 --> 00:00:02,000\nHi, there, you\n\n2\n01:02:03,040 --> 01:02:04,000\none\ntwo\u{a0}x\n\n");
    }

    #[test]
    fn overlapping_lines_are_shown_together() {
        let s = ass(&(d("0:00:03.00", "0:00:06.00", "b") + &d("0:00:01.00", "0:00:04.00", "a") + &d("0:00:01.00", "0:00:04.00", "a")));
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:01,000 --> 00:00:03,000\na\n\n2\n00:00:03,000 --> 00:00:04,000\na\nb\n\n3\n00:00:04,000 --> 00:00:06,000\nb\n\n");
    }

    #[test]
    fn ssa_other_columns_and_line_ends() {
        let s = "[Events]\r\nFormat: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\nDialogue: Marked=0,0:00:00.00,0:00:01.00,*Default,,0000,0000,0000,,ssa\r\n";
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:00,000 --> 00:00:01,000\nssa\n\n");
        let s = "[Events]\nFormat: End, Start, Text\nDialogue: 0:00:02.00,0:00:01.00,a, b\n";
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:01,000 --> 00:00:02,000\na, b\n\n");
    }

    #[test]
    fn drawings_blank_lines_and_open_braces() {
        assert_eq!(plain(r"{\an8\p1}m 0 0 l 10 10{\p0}sign"), "sign");
        assert_eq!(plain(r"{\pos(3,4)}{\pbo2}a\N\N b "), "a\nb");
        assert_eq!(plain("a {open"), "a {open");
        assert_eq!(plain("{{x}é{y}"), "é");
        assert_eq!(plain(r"{\p1}m 0 0"), "");
    }

    #[test]
    fn encodings() {
        let s = ass(&d("0:00:01.00", "0:00:02.00", "é"));
        let want = to_srt(s.as_bytes()).unwrap();
        assert!(want.contains('é'));
        assert_eq!(to_srt(format!("\u{feff}{s}").as_bytes()).unwrap(), want);
        let mut le = vec![0xff, 0xfe];
        le.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(to_srt(&le).unwrap(), want);
        let mut be = vec![0xfe, 0xff];
        be.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(to_srt(&be).unwrap(), want);
        assert_eq!(to_srt(&s.chars().map(|c| c as u8).collect::<Vec<_>>()).unwrap(), want);
        let mut old = ass("").into_bytes();
        old.extend(b"Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,\x93Caf\xe9\x94 \x96 \x80 5\n");
        assert!(to_srt(&old).unwrap().contains("\n“Café” – € 5\n"));
    }

    #[test]
    fn a_file_that_is_cut_off_keeps_its_letters() {
        let s = ass(&(d("0:00:01.00", "0:00:02.00", "été") + &d("0:00:03.00", "0:00:04.00", "à")));
        let first = "1\n00:00:01,000 --> 00:00:02,000\nété\n\n";
        for cut in 1..55 {
            assert!(to_srt(&s.as_bytes()[..s.len() - cut]).unwrap().starts_with(first), "{cut}");
        }
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert!(to_srt(&wide[..wide.len() - 7]).unwrap().starts_with(first));
        for cut in 0..s.len() {
            to_srt(&s.as_bytes()[..cut]); // no panic, wherever it ends
        }
    }

    #[test]
    fn format_line_missing_or_different() {
        let want = "1\n00:00:01,000 --> 00:00:02,000\na, b\n\n";
        assert_eq!(to_srt(("[Events]\n".to_owned() + &d("0:00:01.00", "0:00:02.00", "a, b")).as_bytes()).unwrap(), want);
        assert_eq!(to_srt(b"[events]\nformat: Style , end , START , Text\ndialogue: D, 0:00:02.00 , 0:00:01.00 ,a, b").unwrap(), want);
        // Text first, or no Text: nothing can be told apart, nothing is shown.
        assert_eq!(to_srt(b"[Events]\nFormat: Text, Start, End\nDialogue: a,0:00:01.00,0:00:02.00\n"), None);
    }

    #[test]
    fn odd_times() {
        let s = ass(&(d("", "0:00:02.00", "no") + &d("0:00:01.00", "", "no") + &d("0:00:03.00", "0:00:03.00", "no") + &d("-0:00:01.00", "0:00:01.00", "from the start") + &d("-0:00:03.00", "-0:00:01.00", "no") + &d("0:00:09", "0:00:10.5", "yes")));
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:00,000 --> 00:00:01,000\nfrom the start\n\n2\n00:00:09,000 --> 00:00:10,500\nyes\n\n");
    }

    #[test]
    fn no_words_no_entry() {
        let s = ass(&(d("0:00:01.00", "0:00:02.00", r"{\an8}{\fad(1,2)}") + &d("0:00:01.00", "0:00:02.00", r"\N \N") + &d("0:00:01.00", "0:00:02.00", "")));
        assert_eq!(to_srt(s.as_bytes()), None);
    }

    #[test]
    fn words_that_look_like_markup() {
        assert_eq!(plain("<i>a</i> & b < c --> d"), "<\u{2060}i>a<\u{2060}/i> & b <\u{2060} c --> d");
    }

    /// Made to keep the reader busy: each of these takes a moment, not minutes.
    #[test]
    fn hostile_files_end_soon() {
        let quick = |what: &str, s: String| {
            assert!(s.len() <= MAX_BYTES);
            let t = std::time::Instant::now();
            let out = to_srt(s.as_bytes());
            println!("{what}: {:?}", t.elapsed());
            assert!(t.elapsed().as_secs() < 10, "{what}");
            out
        };
        let room = MAX_BYTES - 200;
        for (what, part) in [("open braces", "{"), ("braces", "{}"), ("drawings", "{\\p1}"), ("backslashes", "\\"), ("breaks", "\\N"), ("tags", "<a")] {
            quick(what, ass(&d("0:00:01.00", "0:00:02.00", &part.repeat(room / part.len()))));
            quick(what, part.repeat(room / part.len()));
        }
        assert_eq!(plain("{{{"), "{{{");
        assert_eq!(plain(&"é".repeat(5000)).chars().count(), MAX_WORDS);
        // One very long line for the whole film, and many short ones over it.
        let at = |i: usize| format!("{}:{:02}:{:02}.{:02}", i / 360_000, i / 6000 % 60, i / 100 % 60, i % 100);
        let short = |n: usize| (0..n).map(|i| d(&at(i + 10), &at(i + 5000), &format!("s{i}"))).collect::<String>();
        let s = quick("one long line", ass(&(d("0:00:00.00", "9:00:00.00", &"word ".repeat(1_600_000)) + &short(90_000)))).unwrap();
        assert!(s.len() < 2 * MAX_OUT);
        // Many long ones that differ at the end only, or not at all.
        let long = (0..3000).map(|i| d(&at(i), &at(360_000 + i), &format!("{}{}", "x".repeat(1900), i % 7))).collect::<String>();
        quick("many long lines", ass(&(long + &short(90_000))));
    }

    #[test]
    fn just_under_the_limit() {
        let l = |i: usize| d(&format!("{}:{:02}:{:02}.00", i / 3600, i / 60 % 60, i % 60), &format!("{}:{:02}:{:02}.50", i / 3600, i / 60 % 60, i % 60 + 1), &format!("{i} {}", "word ".repeat(21)));
        let s = ass(&(0..MAX_LINES).map(l).collect::<String>());
        let rest = MAX_BYTES - s.len() - 3;
        let s = s + "\n; " + &"x".repeat(rest);
        assert_eq!(s.len(), MAX_BYTES);
        let t = std::time::Instant::now();
        let out = to_srt(s.as_bytes()).unwrap();
        println!("{} MB in, {} MB out, {:?}", s.len() >> 20, out.len() >> 20, t.elapsed());
        assert!(out.len() < MAX_OUT * 2 && t.elapsed().as_secs() < 10);
    }

    #[test]
    fn damaged_lines_cost_only_themselves() {
        let s = ass(&("Dialogue: 0,x\nDialogue: 0,0:00:aa.00,0:00:02.00,D,,0,0,0,,no\n".to_owned() + &d("0:00:05.00", "0:00:02.00", "backwards") + &d("0:00:01.00", "0:00:02.é", "no") + &d("99999999999:00:01.00", "0:00:02.00", "no") + &d("0:00:01.00", "0:00:02.00", "yes")));
        assert_eq!(to_srt(s.as_bytes()).unwrap(), "1\n00:00:01,000 --> 00:00:02,000\nyes\n\n");
        assert_eq!(to_srt(b""), None);
        assert_eq!(to_srt(b"[Events]\nFormat: Text\nDialogue: a\nFormat:\nDialogue:\n"), None);
        assert_eq!(to_srt(&vec![b' '; MAX_BYTES + 1]), None);
    }

    #[test]
    fn many_lines_at_once_stay_quick() {
        let s = ass(&(0..60_000).map(|i| d("0:00:01.00", &format!("9:{:02}:{:02}.{:02}", i / 6000, i / 100 % 60, i % 100), &format!("l{i}"))).collect::<String>());
        let t = std::time::Instant::now();
        assert!(to_srt(s.as_bytes()).unwrap().len() < 2 * MAX_OUT);
        assert!(t.elapsed().as_secs() < 5);
    }
}
