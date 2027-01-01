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
type Words = Vec<Vec<Word>>; // one list per line, empty if the line has no word times

struct Word {
    start: u64,
    end: u64,
    at: usize,  // letters before it in the line
    len: usize, // its own letters
}

// The parts of LRCLIB's Lyricsfile (YAML) that word timing needs
#[derive(serde::Deserialize)]
struct Lyricsfile {
    #[serde(default)]
    lines: Vec<FileLine>,
}

#[derive(serde::Deserialize)]
struct FileLine {
    text: String,
    start_ms: u64,
    end_ms: Option<u64>,
    #[serde(default)]
    words: Vec<FileWord>,
}

#[derive(serde::Deserialize)]
struct FileWord {
    text: String,
    start_ms: u64,
    end_ms: Option<u64>,
}

struct Song {
    key: String,
    lines: Lines,
    words: Words,
}

static SONG: Mutex<Song> = Mutex::new(Song {
    key: String::new(),
    lines: Vec::new(),
    words: Vec::new(),
});

fn song() -> MutexGuard<'static, Song> {
    SONG.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(track: &Track) -> String {
    format!(
        "{}\u{1}{}\u{1}{}",
        track.title,
        track.artist,
        track.duration_ms / 1000
    )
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
        song.words.clear();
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
                Ok((lines, words)) => {
                    song.lines = lines;
                    song.words = words;
                }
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

// Word-timed lyrics from a hit with the exact title and about the same length
fn word_timed(list: &JsonArray, want: &str, seconds: u64) -> Option<(Lines, Words)> {
    let mut hits: Vec<(f64, String)> = (0..list.Size().ok()?)
        .filter_map(|i| list.GetObjectAt(i).ok())
        .filter_map(|hit| {
            if !hit.GetNamedBoolean(h!("hasWordSync")).ok()? {
                return None;
            }
            let name = normalize(&hit.GetNamedString(h!("trackName")).ok()?.to_string());
            let diff = (hit.GetNamedNumber(h!("duration")).ok()? - seconds as f64).abs();
            let file = hit.GetNamedString(h!("lyricsfile")).ok()?.to_string();
            (name == want && diff <= 3.0).then_some((diff, file))
        })
        .collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits.iter().find_map(|(_, file)| parse_words(file))
}

fn parse_words(file: &str) -> Option<(Lines, Words)> {
    let mut file: Lyricsfile = serde_yaml_ng::from_str(file).ok()?;
    file.lines.sort_by_key(|l| l.start_ms);
    let (mut lines, mut words) = (Lines::new(), Words::new());

    for (i, line) in file.lines.iter().enumerate() {
        let next = file.lines.get(i + 1).map(|l| l.start_ms);
        let end = line.end_ms.or(next).unwrap_or(line.start_ms + 5000);
        let text = match line.text.trim() {
            "" | "♪" => DOTS,
            t => t,
        };

        // find where each word sits inside the line
        let mut timed = Vec::new();
        let mut from = 0; // bytes already matched
        for (j, word) in line.words.iter().enumerate() {
            let part = word.text.trim();
            let Some(found) = text[from..].find(part).filter(|_| !part.is_empty()) else {
                continue;
            };
            let byte = from + found;
            from = byte + part.len();
            let until = line.words.get(j + 1).map_or(end, |w| w.start_ms);
            timed.push(Word {
                start: word.start_ms,
                end: word.end_ms.unwrap_or(until),
                at: text[..byte].chars().count(),
                len: part.chars().count(),
            });
        }
        lines.push((line.start_ms, text.to_string()));
        words.push(timed);

        // a long silence after the line gets the three dots
        if text != DOTS && next.is_some_and(|n| n.saturating_sub(end) > 5000) {
            lines.push((end, DOTS.to_string()));
            words.push(Vec::new());
        }
    }

    words
        .iter()
        .any(|w| !w.is_empty())
        .then_some((lines, words))
}

fn fetch(title: &str, artist: &str, seconds: u64) -> Result<(Lines, Words)> {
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

        if let Some(found) = word_timed(&list, &want, seconds) {
            return Ok(found);
        }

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
                (same && diff <= 3.0).then_some((diff, lrc))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));

        if let Some((_, lrc)) = best {
            return Ok((parse(&lrc), Words::new()));
        }
    }
    Ok((Lines::new(), Words::new()))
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

// Progress for the wave, 0 to 1. Uses real word times when the song has them,
// otherwise the pace inside the line is estimated.
pub fn sung(track: &Track) -> f32 {
    let song = song();
    if song.key != key(track) || song.lines.is_empty() {
        return 1.0;
    }
    let position = track.position() + LEAD_MS;
    // the range where the three dots go from unlit to all lit
    let dots =
        |passed: u64, length: u64| 0.3 + 0.35 * (passed as f32 / length.max(1) as f32).min(1.0);
    let next = song.lines.partition_point(|l| l.0 <= position);
    let Some(i) = next.checked_sub(1) else {
        return dots(position, song.lines[0].0);
    };
    let (start, text) = &song.lines[i];
    let gap = song
        .lines
        .get(i + 1)
        .map_or(u64::MAX, |next| next.0 - start);
    let passed = position.saturating_sub(*start);
    if text == DOTS {
        return dots(passed, gap);
    }
    if let Some(words) = song.words.get(i).filter(|w| !w.is_empty()) {
        return by_words(words, position, text.chars().count());
    }
    // about 140 ms a letter, but always done before the next line
    let guess = text.chars().count() as u64 * 140 + 500;
    let length = guess.min(gap.saturating_mul(9) / 10).max(1);
    (passed as f32 / length as f32).min(1.0)
}

// Turns "this many letters are sung" into the number fx::wave_text expects
fn by_words(words: &[Word], position: u64, count: usize) -> f32 {
    const SPREAD: f32 = 3.0; // same as in fx::wave_text
    let mut letters = 0.0;
    if let Some(word) = words.iter().rev().find(|w| w.start <= position) {
        let length = word.end.saturating_sub(word.start).max(1);
        let part = ((position - word.start) as f32 / length as f32).min(1.0);
        letters = word.at as f32 + word.len as f32 * part;
    }
    // after the last word, let the crest drift off the end
    if let Some(last) = words.last() {
        letters += position.saturating_sub(last.end) as f32 / 60.0;
    }
    ((letters - 0.5 + SPREAD * 2.0) / (count as f32 + SPREAD * 4.0)).min(1.0)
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
