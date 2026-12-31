use crate::media::{self, Track};
use std::{
    sync::{Mutex, MutexGuard},
    thread,
};
use windows::{
    Data::Json::JsonArray,
    Foundation::Uri,
    Web::Http::HttpClient,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, Result, h},
};

const LEAD_MS: u64 = 250; // highlight a touch early
const DOTS: &str = "• • •"; // intro and instrumental breaks

type Lines = Vec<(u64, String)>;

struct Song {
    key: String,
    lines: Lines,
}

static SONG: Mutex<Song> = Mutex::new(Song {
    key: String::new(),
    lines: Vec::new(),
});

fn song() -> MutexGuard<'static, Song> {
    SONG.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(track: &Track) -> String {
    format!("{}\u{1}{}", track.title, track.artist)
}

// Fetches once per song, on its own thread
pub fn request(window: isize) {
    let Some((key, title, artist, seconds)) = media::now()
        .as_ref()
        .filter(|t| t.duration_ms > 0)
        .map(|t| {
            (
                key(t),
                t.title.clone(),
                t.artist.clone(),
                t.duration_ms / 1000,
            )
        })
    else {
        return;
    };
    {
        let mut song = song();
        if song.key == key {
            return;
        }
        song.key = key.clone();
        song.lines.clear();
    }
    thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let result = fetch(&title, &artist, seconds);
        {
            let mut song = song();
            if song.key != key {
                return; // the track already changed
            }
            match result {
                Ok(lines) => song.lines = lines,
                Err(_) => return song.key.clear(), // offline: retry later
            }
        }
        unsafe {
            let hwnd = HWND(window as *mut _);
            let _ = PostMessageW(Some(hwnd), media::WM_MEDIA, WPARAM(0), LPARAM(0));
        }
    });
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

// "Song (Official Video) feat. X" -> "Song"
fn strip(s: &str) -> String {
    let s = &s[..s.find(['(', '[', '【', '|', '｜']).unwrap_or(s.len())];
    let lower = s.to_ascii_lowercase();
    let cut = [" feat.", " feat ", " ft.", " ft "]
        .iter()
        .filter_map(|m| lower.find(m))
        .min();
    s[..cut.unwrap_or(s.len())].trim().to_string()
}

fn candidates(title: &str, artist: &str) -> Vec<(String, String)> {
    let artist = artist
        .trim_end_matches(" - Topic")
        .trim_end_matches("VEVO")
        .trim()
        .to_string();
    let mut list = Vec::new();
    if let Some((left, right)) = title.split_once(" - ") {
        list.push((strip(right), left.trim().to_string())); // YouTube: Artist - Song
        list.push((strip(left), artist.clone())); // Spotify: Song - Remastered
    }
    list.push((strip(title), artist));
    list.retain(|(track, _)| !track.is_empty());
    list
}

fn fetch(title: &str, artist: &str, seconds: u64) -> Result<Lines> {
    let client = HttpClient::new()?;
    client
        .DefaultRequestHeaders()?
        .UserAgent()?
        .TryParseAdd(h!("Belovyn/0.2"))?;
    let escape = |s: &str| Uri::EscapeComponent(&HSTRING::from(s));

    for (track, artist) in candidates(title, artist) {
        let url = format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            escape(&track)?,
            escape(&artist)?
        );
        let uri = Uri::CreateUri(&HSTRING::from(url))?;
        let list = JsonArray::Parse(&client.GetStringAsync(&uri)?.get()?)?;
        let want = normalize(&track);

        // the title must match, then the closest duration wins
        let best = (0..list.Size()?)
            .filter_map(|i| list.GetObjectAt(i).ok())
            .filter_map(|hit| {
                let lrc = hit.GetNamedString(h!("syncedLyrics")).ok()?.to_string();
                let name = normalize(&hit.GetNamedString(h!("trackName")).ok()?.to_string());
                let diff = (hit.GetNamedNumber(h!("duration")).ok()? - seconds as f64).abs();
                let same = name == want
                    || (name.len().min(want.len()) >= 4
                        && (name.contains(&want) || want.contains(&name)));
                (same && diff <= 15.0).then_some((diff, lrc))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));

        if let Some((_, lrc)) = best {
            return Ok(parse(&lrc));
        }
    }
    Ok(Vec::new())
}

// "[01:02.50]text"
fn parse(lrc: &str) -> Lines {
    let mut lines = Lines::new();
    for row in lrc.lines() {
        let Some((tag, text)) = row.strip_prefix('[').and_then(|r| r.split_once(']')) else {
            continue;
        };
        let Some((min, sec)) = tag.split_once(':') else {
            continue;
        };
        let (Ok(min), Ok(sec)) = (min.parse::<u64>(), sec.parse::<f64>()) else {
            continue;
        };
        let text = match text.trim() {
            "" | "♪" => DOTS,
            t => t,
        };
        lines.push((min * 60_000 + (sec * 1000.0) as u64, text.to_string()));
    }
    lines.sort_by_key(|l| l.0);
    lines
}

// The line being sung right now
pub fn line(track: &Track) -> Option<String> {
    let song = song();
    if song.key != key(track) || song.lines.is_empty() {
        return None;
    }
    let position = track.position() + LEAD_MS;
    let next = song.lines.partition_point(|l| l.0 <= position);
    Some(match next.checked_sub(1) {
        Some(i) => song.lines[i].1.clone(),
        None => DOTS.to_string(),
    })
}
// Every line with its start time, plus the one being sung (None if no lyrics)
pub fn with<R>(track: &Track, f: impl FnOnce(&[(u64, String)], Option<usize>) -> R) -> Option<R> {
    let song = song();
    if song.key != key(track) || song.lines.is_empty() {
        return None;
    }
    let position = track.position() + LEAD_MS;
    let next = song.lines.partition_point(|l| l.0 <= position);
    Some(f(&song.lines, next.checked_sub(1)))
}

// How much of the current line has been sung, 0 to 1.
// The lyrics only time whole lines, so the pace inside a line is estimated.
pub fn sung(track: &Track) -> f32 {
    with(track, |lines, current| {
        let position = track.position() + LEAD_MS;
        // the range where the three dots go from unlit to all lit
        let dots =
            |passed: u64, length: u64| 0.3 + 0.35 * (passed as f32 / length.max(1) as f32).min(1.0);
        let Some(i) = current else {
            return dots(position, lines[0].0);
        };
        let (start, text) = &lines[i];
        let gap = lines.get(i + 1).map_or(u64::MAX, |next| next.0 - start);
        let passed = position.saturating_sub(*start);
        if text == DOTS {
            return dots(passed, gap);
        }
        // about 140 ms a letter, but always done before the next line
        let guess = text.chars().count() as u64 * 140 + 500;
        let length = guess.min(gap.saturating_mul(9) / 10).max(1);
        (passed as f32 / length as f32).min(1.0)
    })
    .unwrap_or(1.0)
}

// Milliseconds until the next line, so nothing has to poll
pub fn next_in(track: &Track) -> Option<u32> {
    let song = song();
    if !track.playing || song.key != key(track) {
        return None;
    }
    let position = track.position() + LEAD_MS;
    let next = song.lines.partition_point(|l| l.0 <= position);
    song.lines
        .get(next)
        .map(|l| (l.0 - position).max(100) as u32)
}
